//! Server "resolve by id" for emojis and stickers (monorepo `emoji-sticker-permanent`, 8cda595d1):
//! `POST /v1/servers/:sid/emojis/resolve` and `.../stickers/resolve`, body `{ "ids": [<=100 uuids] }`, reply `{ "emojis": [...] }` /
//! `{ "stickers": [...] }` in the list row shape, retired rows included (flagged `retired: true`). Member-gated; bucket `emojiResolve`
//! 10 requests / 10 s per route per user.
//!
//! How the phone uses it:
//!  * An id a loaded server list does not name and the archive has never seen is `loading` (not `unavailable`) while the server may still
//!    know it; the state call queues the id here (`Registry::want`). `ensure_server_*` then flushes: debounce, one request of <= 100 ids
//!    per server, paced under the limit, back-off on 429. Rows found go into the permanent archive (`archive_put`).
//!  * A 200 reply WITHOUT an id is the one definitive "gone": the id is remembered missing for the session -> `unavailable` (`:name:`).
//!  * Network error / 5xx / 408 / 429 / malformed 200: the id stays unknown and retries on the existing back-off (`retry_delay_ms`).
//!  * 404 for the route itself (prod today: "Cannot POST ..."): resolving is off for that kind for the session; behaviour falls back to
//!    exactly what shipped before (list + archive only), no loop. 403 / a feature 404 / any other 4xx: stop asking about that server.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use cl_net::NetError;
use serde_json::{json, Value};

use crate::art_retention::{retry_delay_ms, ArchiveRow, Flight, RETRY_MS};
use crate::engine::{Engine, EngineEvent};
use crate::server_emoji::ServerEmoji;

/// Ids per request (the API DTO's `ArrayMaxSize`).
pub const MAX_IDS: usize = 100;
/// A scroll-back queues many ids within this window; they leave as one request.
pub const DEBOUNCE_MS: u64 = 250;
/// Client-side pacing: at most this many requests per kind in any `WINDOW_MS` (the server allows 10 per 10 s; keep two spare).
pub const WINDOW_MAX: usize = 8;
pub const WINDOW_MS: u64 = 10_000;
/// 429 back-off: starts here (or `Retry-After` when longer), doubles per consecutive 429, capped.
pub const BACKOFF_START_MS: u64 = 10_000;
pub const BACKOFF_MAX_MS: u64 = 120_000;
/// Attempts of one flush task before it parks the ids (they stay unknown; the next state call that meets them starts it again).
const MAX_ATTEMPTS: u32 = RETRY_MS.len() as u32 + 3;

/// Unique ids, first-seen order, in requests of at most `MAX_IDS`.
pub fn plan_batches(ids: &[String]) -> Vec<Vec<String>> {
    let mut seen = HashSet::new();
    let uniq: Vec<String> = ids.iter().filter(|i| seen.insert((*i).clone())).cloned().collect();
    uniq.chunks(MAX_IDS).map(<[String]>::to_vec).collect()
}

/// Request pacing + 429 back-off for one route (pure: the caller passes the clock in ms).
#[derive(Default, Debug)]
pub struct Gate { sent: VecDeque<u64>, blocked_until: u64, backoff_ms: u64 }

impl Gate {
    /// Milliseconds to wait before the next request may go (0 = now).
    pub fn wait_ms(&mut self, now: u64) -> u64 {
        while self.sent.front().is_some_and(|t| t + WINDOW_MS <= now) { self.sent.pop_front(); }
        let window = if self.sent.len() >= WINDOW_MAX { self.sent[0] + WINDOW_MS - now } else { 0 };
        window.max(self.blocked_until.saturating_sub(now))
    }
    pub fn record_sent(&mut self, now: u64) { self.sent.push_back(now); }
    /// A 429: block for `Retry-After` or the doubling back-off, whichever is longer. Returns the delay.
    pub fn on_throttled(&mut self, now: u64, retry_after_s: Option<u64>) -> u64 {
        self.backoff_ms = if self.backoff_ms == 0 { BACKOFF_START_MS } else { (self.backoff_ms * 2).min(BACKOFF_MAX_MS) };
        let delay = self.backoff_ms.max(retry_after_s.unwrap_or(0).saturating_mul(1000).min(BACKOFF_MAX_MS));
        self.blocked_until = now + delay;
        delay
    }
    pub fn on_ok(&mut self) { self.backoff_ms = 0; }
}

/// What one resolve reply means.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// A 200: the rows the server returned. Any asked id NOT among them is definitively gone.
    Rows(Vec<ServerEmoji>),
    /// 404 for the route itself: an API that predates it.
    RouteAbsent,
    /// 403, a feature 404 ("Server not found"), or any other 4xx: stop asking about this server.
    Stop,
    /// 429 (with `Retry-After` seconds): back off, ids stay unknown.
    Throttled(Option<u64>),
    /// Network error, timeout, 5xx, 408, malformed 200: ids stay unknown, retry on the back-off.
    Transient,
}

/// The framework's own "Cannot POST /v1/..." (or an empty / bare "Not Found"): the route does not exist. A feature 404 carries its own sentence.
pub fn is_route_absent(message: &str) -> bool {
    let m = message.trim();
    m.is_empty() || m.starts_with("Cannot ") || m.eq_ignore_ascii_case("not found")
}

pub fn classify(kind: &str, server_id: &str, r: &Result<Value, NetError>) -> Outcome {
    match r {
        Ok(v) => {
            let key = if kind == "sticker" { "stickers" } else { "emojis" };
            // A 200 without the expected array is malformed, never "everything is gone".
            let Some(arr) = v.get(key).filter(|a| a.is_array()) else { return Outcome::Transient };
            let rows = if kind == "sticker" {
                crate::stickers::parse_list(arr, server_id).iter().map(crate::stickers::ServerSticker::as_emoji).collect()
            } else {
                crate::server_emoji::parse_list(arr, server_id)
            };
            Outcome::Rows(rows)
        }
        Err(NetError::Api { status: 404, message, .. }) if is_route_absent(message) => Outcome::RouteAbsent,
        Err(NetError::Api { status: 429, retry_after, .. }) => Outcome::Throttled(*retry_after),
        Err(NetError::Api { status, .. }) if *status >= 500 || *status == 408 => Outcome::Transient,
        Err(NetError::Api { status: 401, .. }) => Outcome::Transient, // mid-rotation; the session layer owns it
        Err(NetError::Api { .. }) => Outcome::Stop,
        Err(_) => Outcome::Transient,
    }
}

/// Session-lifetime bookkeeping: what is wanted, what is definitively gone, where asking is off. Pure; the engine holds one.
#[derive(Default)]
pub struct Registry {
    pending: HashMap<(String, String), Vec<String>>,
    missing: HashSet<(String, String, String)>,
    stopped: HashSet<(String, String)>,
    off: HashSet<String>,
    gates: HashMap<String, Gate>,
}

impl Registry {
    /// May the server still be asked about (`kind`, `server_id`)?
    pub fn can_ask(&self, kind: &str, server_id: &str) -> bool {
        !self.off.contains(kind) && !self.stopped.contains(&(kind.to_owned(), server_id.to_owned()))
    }
    pub fn is_missing(&self, kind: &str, server_id: &str, id: &str) -> bool {
        self.missing.contains(&(kind.to_owned(), server_id.to_owned(), id.to_owned()))
    }
    /// Queue an id (no-op when asking is off, the id is known gone, or it is already queued). True when it is (now) queued.
    pub fn want(&mut self, kind: &str, server_id: &str, id: &str) -> bool {
        if !self.can_ask(kind, server_id) || self.is_missing(kind, server_id, id) { return false; }
        let q = self.pending.entry((kind.to_owned(), server_id.to_owned())).or_default();
        if !q.iter().any(|x| x == id) { q.push(id.to_owned()); }
        true
    }
    /// Pop up to `MAX_IDS` queued ids.
    pub fn take_batch(&mut self, kind: &str, server_id: &str) -> Vec<String> {
        let Some(q) = self.pending.get_mut(&(kind.to_owned(), server_id.to_owned())) else { return vec![] };
        let n = q.len().min(MAX_IDS);
        q.drain(..n).collect()
    }
    /// Put a batch back at the front (the request failed transiently).
    pub fn requeue(&mut self, kind: &str, server_id: &str, ids: Vec<String>) {
        let q = self.pending.entry((kind.to_owned(), server_id.to_owned())).or_default();
        let rest = std::mem::take(q);
        *q = ids;
        for r in rest { if !q.contains(&r) { q.push(r); } }
    }
    pub fn mark_missing(&mut self, kind: &str, server_id: &str, ids: &[String]) {
        for i in ids { self.missing.insert((kind.to_owned(), server_id.to_owned(), i.clone())); }
    }
    pub fn stop_server(&mut self, kind: &str, server_id: &str) {
        self.stopped.insert((kind.to_owned(), server_id.to_owned()));
        self.pending.remove(&(kind.to_owned(), server_id.to_owned()));
    }
    pub fn disable_kind(&mut self, kind: &str) {
        self.off.insert(kind.to_owned());
        self.pending.retain(|(k, _), _| k != kind);
    }
    pub fn gate(&mut self, kind: &str) -> &mut Gate { self.gates.entry(kind.to_owned()).or_default() }
    pub fn has_pending(&self, kind: &str, server_id: &str) -> bool {
        self.pending.get(&(kind.to_owned(), server_id.to_owned())).is_some_and(|q| !q.is_empty())
    }
}

fn registry() -> &'static Mutex<Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(Default::default)
}
fn reg<T>(f: impl FnOnce(&mut Registry) -> T) -> T { f(&mut registry().lock().unwrap_or_else(|p| p.into_inner())) }
fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// What `server_*_state` should say for an id the loaded list lacks and the archive has never seen.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Ask {
    /// Not askable (or asked and gone): `unavailable`.
    No,
    /// Queued or being resolved: `loading`.
    Pending,
}

impl Engine {
    fn is_member_of(&self, server_id: &str) -> bool {
        self.servers().is_some_and(|l| l.iter().any(|s| s.server_id == server_id))
    }

    /// Sync, no network: queue `id` for a by-id resolve when the server may know it. `Pending` = show `loading`; the UI's `ensure_*` call
    /// (it fires on `loading`) flushes the queue. Only ids of servers the user is a member of, and only UUIDs (the route 400s on others).
    pub(crate) fn resolve_ask(&self, kind: &str, server_id: &str, id: &str) -> Ask {
        if !crate::stickers::is_uuid(id) || !crate::stickers::is_uuid(server_id) || !self.is_member_of(server_id) { return Ask::No; }
        if reg(|r| r.want(kind, server_id, id)) { Ask::Pending } else { Ask::No }
    }

    async fn resolve_call(&self, kind: &str, server_id: &str, ids: &[String]) -> Result<Value, NetError> {
        let noun = if kind == "sticker" { "stickers" } else { "emojis" };
        let body = json!({ "ids": ids });
        // The caller owns the 429 back-off (`Gate`), so the client must not sit and wait it out in line.
        self.api.request_no_429_wait::<Value>(cl_net::reqwest::Method::POST, &format!("/servers/{server_id}/{noun}/resolve"), Some(&body), true).await
    }

    fn resolve_changed(&self, kind: &str) {
        let slot = if kind == "sticker" { crate::stickers::CHANGED_SLOT } else { crate::server_emoji::CHANGED_SLOT };
        self.emit(EngineEvent::OwnDataChanged(slot.into()));
    }

    /// Resolve everything queued for (`kind`, server): debounce, batches of <= 100, paced, back-off on 429, one task per server.
    pub(crate) async fn flush_resolves(&self, kind: &str, server_id: &str) {
        if !reg(|r| r.has_pending(kind, server_id)) { return; }
        let Some(_g) = Flight::begin(format!("resolve:{kind}:{server_id}")) else { return };
        tokio::time::sleep(Duration::from_millis(DEBOUNCE_MS)).await;
        let mut attempts = 0u32;
        loop {
            let batch = reg(|r| r.take_batch(kind, server_id));
            if batch.is_empty() { return; }
            // Drop ids that arrived in a list / the archive while queued: nothing to ask about them.
            let known: HashSet<String> = self.archive_ids(kind);
            let batch: Vec<String> = batch.into_iter().filter(|i| !known.contains(i)).collect();
            if batch.is_empty() { continue; }
            loop {
                let w = reg(|r| r.gate(kind).wait_ms(now_ms()));
                if w == 0 { break; }
                tokio::time::sleep(Duration::from_millis(w)).await;
            }
            reg(|r| r.gate(kind).record_sent(now_ms()));
            let result = self.resolve_call(kind, server_id, &batch).await;
            match classify(kind, server_id, &result) {
                Outcome::Rows(found) => {
                    reg(|r| r.gate(kind).on_ok());
                    attempts = 0;
                    self.archive_put(kind, &found);
                    // Only rows we can actually draw count as found; the rest of the asked ids are definitively gone.
                    let got: HashSet<&str> = found.iter().filter(|e| !e.key_b64.is_empty() && !e.nonce_b64.is_empty()).map(|e| e.emoji_id.as_str()).collect();
                    let gone: Vec<String> = batch.iter().filter(|i| !got.contains(i.as_str())).cloned().collect();
                    reg(|r| r.mark_missing(kind, server_id, &gone));
                    self.resolve_changed(kind);
                }
                Outcome::RouteAbsent => { reg(|r| r.disable_kind(kind)); self.resolve_changed(kind); return; }
                Outcome::Stop => { reg(|r| r.stop_server(kind, server_id)); self.resolve_changed(kind); return; }
                Outcome::Throttled(ra) => {
                    attempts += 1;
                    let delay = reg(|r| { r.requeue(kind, server_id, batch); r.gate(kind).on_throttled(now_ms(), ra) });
                    if attempts >= MAX_ATTEMPTS { return; }
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                Outcome::Transient => {
                    attempts += 1;
                    reg(|r| r.requeue(kind, server_id, batch));
                    if attempts >= MAX_ATTEMPTS { return; }
                    tokio::time::sleep(Duration::from_millis(retry_delay_ms(attempts - 1))).await;
                }
            }
        }
    }

    /// The image path's hook (`server_*_image`): ask the server about one id now and answer from the archive afterwards.
    /// `None` = not (yet) resolvable; the state call says whether that is `loading` or `unavailable`.
    pub(crate) async fn remote_resolve_by_id(&self, kind: &str, server_id: &str, id: &str) -> Option<ArchiveRow> {
        if self.resolve_ask(kind, server_id, id) == Ask::No { return None; }
        self.flush_resolves(kind, server_id).await;
        self.archived(kind, id)
    }

    /// Is this id definitively gone on the server (a 200 reply left it out)?
    pub(crate) fn resolve_confirmed_missing(&self, kind: &str, server_id: &str, id: &str) -> bool {
        reg(|r| r.is_missing(kind, server_id, id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<String> { (0..n).map(|i| format!("id{i}")).collect() }
    fn api(status: u16, message: &str, ra: Option<u64>) -> Result<Value, NetError> {
        Err(NetError::Api { status, message: message.into(), code: None, retry_after: ra })
    }
    const SID: &str = "0b8f3c1e-1111-4222-8333-444455556666";
    const E1: &str = "aaaaaaaa-1111-4222-8333-444455556661";
    const E2: &str = "aaaaaaaa-1111-4222-8333-444455556662";

    fn emoji_row(id: &str, retired: bool) -> Value {
        json!({ "emoji_id": id, "server_id": SID, "name": "wave", "attachment_id": format!("att-{id}"), "key_b64": "a2V5", "nonce_b64": "bm9uY2U=",
            "animated": false, "retired": retired })
    }

    #[test]
    fn batches_are_deduplicated_and_at_most_100() {
        assert!(plan_batches(&[]).is_empty());
        let mut v = ids(250);
        v.extend(ids(10)); // duplicates
        let b = plan_batches(&v);
        assert_eq!(b.iter().map(Vec::len).collect::<Vec<_>>(), vec![100, 100, 50]);
        assert_eq!(b[0][0], "id0");
        assert_eq!(plan_batches(&ids(100)).len(), 1);
        assert_eq!(plan_batches(&ids(101)).len(), 2);
    }

    #[test]
    fn a_scroll_back_queues_into_one_take() {
        let mut r = Registry::default();
        for i in ids(30) { assert!(r.want("emoji", SID, &i)); }
        for i in ids(30) { r.want("emoji", SID, &i); } // asked again: no duplicates
        let b = r.take_batch("emoji", SID);
        assert_eq!(b.len(), 30);
        assert!(r.take_batch("emoji", SID).is_empty());
        assert!(!r.has_pending("emoji", SID));
        for i in ids(150) { r.want("emoji", SID, &i); }
        assert_eq!(r.take_batch("emoji", SID).len(), 100);
        assert_eq!(r.take_batch("emoji", SID).len(), 50);
    }

    #[test]
    fn a_failed_batch_goes_back_to_the_front_without_duplicates() {
        let mut r = Registry::default();
        r.want("emoji", SID, "a"); r.want("emoji", SID, "b");
        let b = r.take_batch("emoji", SID);
        r.want("emoji", SID, "c");
        r.requeue("emoji", SID, b);
        assert_eq!(r.take_batch("emoji", SID), vec!["a", "b", "c"]);
    }

    #[test]
    fn a_200_without_the_id_is_gone_but_a_malformed_200_is_not() {
        let ok = Ok(json!({ "emojis": [emoji_row(E1, true)] }));
        let Outcome::Rows(rows) = classify("emoji", SID, &ok) else { panic!("rows") };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].emoji_id, E1, "retired rows are rows");
        // E2 was asked and is not in the reply: the caller marks it missing (definitive).
        let Outcome::Rows(none) = classify("emoji", SID, &Ok(json!({ "emojis": [] }))) else { panic!("rows") };
        assert!(none.is_empty());
        for bad in [json!({}), json!([]), json!({ "emojis": "x" }), json!({ "stickers": [] })] {
            assert_eq!(classify("emoji", SID, &Ok(bad.clone())), Outcome::Transient, "{bad} must stay unknown");
        }
        let st = Ok(json!({ "stickers": [{ "sticker_id": E1, "server_id": SID, "name": "wave", "attachment_id": "att-1", "key_b64": "a2V5", "nonce_b64": "bm9uY2U=", "animated": true, "retired": true }] }));
        let Outcome::Rows(rows) = classify("sticker", SID, &st) else { panic!("sticker rows") };
        assert_eq!((rows[0].emoji_id.as_str(), rows[0].animated), (E1, true));
    }

    #[test]
    fn a_404_for_the_route_turns_resolving_off_but_a_feature_404_only_stops_that_server() {
        for m in ["Cannot POST /v1/servers/x/emojis/resolve", "Not Found", "", "  "] {
            assert_eq!(classify("emoji", SID, &api(404, m, None)), Outcome::RouteAbsent, "{m:?}");
        }
        assert_eq!(classify("emoji", SID, &api(404, "Server not found", None)), Outcome::Stop);
        assert_eq!(classify("emoji", SID, &api(403, "You are not a member of this server", None)), Outcome::Stop);
        assert_eq!(classify("emoji", SID, &api(400, "ids must be a UUID", None)), Outcome::Stop);

        let mut r = Registry::default();
        r.want("emoji", SID, E1);
        r.disable_kind("emoji");
        assert!(!r.can_ask("emoji", SID) && !r.can_ask("emoji", "other"), "off for every server of that kind");
        assert!(!r.want("emoji", SID, E2), "nothing is queued once off: no loop");
        assert!(!r.has_pending("emoji", SID));
        assert!(r.can_ask("sticker", SID), "the other kind is independent");
        let mut r = Registry::default();
        r.stop_server("emoji", SID);
        assert!(!r.can_ask("emoji", SID) && r.can_ask("emoji", "other"));
    }

    #[test]
    fn transient_failures_keep_the_id_unknown() {
        for r in [api(500, "x", None), api(502, "x", None), api(503, "x", None), api(408, "x", None), api(401, "x", None),
                  Err(NetError::Offline("down".into())), Err(NetError::Timeout), Err(NetError::Decode("bad".into()))] {
            assert_eq!(classify("emoji", SID, &r), Outcome::Transient, "{r:?}");
        }
    }

    #[test]
    fn missing_ids_are_remembered_and_not_asked_again() {
        let mut r = Registry::default();
        r.mark_missing("emoji", SID, &[E1.to_string()]);
        assert!(r.is_missing("emoji", SID, E1) && !r.is_missing("emoji", SID, E2) && !r.is_missing("sticker", SID, E1));
        assert!(!r.want("emoji", SID, E1));
        assert!(r.want("emoji", SID, E2));
    }

    #[test]
    fn pacing_never_exceeds_the_window_budget() {
        let mut g = Gate::default();
        for i in 0..WINDOW_MAX as u64 { assert_eq!(g.wait_ms(i * 10), 0); g.record_sent(i * 10); }
        // The window is full: wait until the oldest leaves it.
        assert_eq!(g.wait_ms(100), WINDOW_MS - 100);
        assert_eq!(g.wait_ms(WINDOW_MS), 0, "the first one has left the window");
    }

    #[test]
    fn a_429_backs_off_and_doubles_to_a_cap_and_success_resets() {
        let mut g = Gate::default();
        assert_eq!(g.on_throttled(1_000, None), BACKOFF_START_MS);
        assert_eq!(g.wait_ms(1_000), BACKOFF_START_MS);
        assert_eq!(g.wait_ms(1_000 + BACKOFF_START_MS), 0);
        assert_eq!(g.on_throttled(0, None), BACKOFF_START_MS * 2);
        for _ in 0..10 { g.on_throttled(0, None); }
        assert_eq!(g.on_throttled(0, None), BACKOFF_MAX_MS);
        g.on_ok();
        assert_eq!(g.on_throttled(0, None), BACKOFF_START_MS, "success resets the ladder");
        // Retry-After longer than the ladder wins (capped).
        let mut g = Gate::default();
        assert_eq!(g.on_throttled(0, Some(45)), 45_000);
        assert_eq!(g.on_throttled(0, Some(9_999)), BACKOFF_MAX_MS);
        assert_eq!(classify("emoji", SID, &api(429, "Too Many Requests", Some(7))), Outcome::Throttled(Some(7)));
    }
}
