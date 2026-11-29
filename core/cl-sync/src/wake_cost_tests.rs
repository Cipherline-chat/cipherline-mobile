//! wake-cost: what one push-wake pass and one foreground return cost, request by request, against a fake server that has
//! `servers` servers of `CHANNELS` text channels each (and, per server, 3 categories + 2 dividers, a 25-member roster and a few
//! channels with standing unread). Every request is recorded with the size of its body, so the numbers in
//! `docs/handoff/wake-cost.md` come from here. Run with `-- --nocapture --test-threads=1` to print the tables.
//!
//! The fake speaks the API of `origin/main` (`GET /servers/:id/{categories,channels,unread,dividers,members,roles}`,
//! `GET /channels/:id/messages?limit=&before_id=|after_id=`, `GET /messages/pull`, `GET /conversations/read-states`, `GET /friends`).
//! It can also speak the NEW cross-server `GET /unread` (`with_unread_all`) so the feature-detect path is tested too.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::engine::Engine;
use crate::key_pacing::tests::{engine_on, serve};

pub(crate) const CHANNELS: usize = 8;
const STANDING_UNREAD_CHANNELS: usize = 2;
const HISTORY: usize = 50;

#[derive(Clone)]
pub(crate) struct Msg { pub id: String, pub at: String, pub row: Value }

#[derive(Default)]
pub(crate) struct World {
    pub servers: Vec<String>,
    /// channel id -> (server id, unread, messages oldest first)
    pub chans: HashMap<String, (String, u32, Vec<Msg>)>,
    pub order: Vec<String>,
    pub seq: u64,
    pub unread_all: bool,
    pub fail_all: bool,
    pub dm_envelopes: Vec<Value>,
}

pub(crate) struct Fake {
    pub world: Arc<Mutex<World>>,
    pub reqs: Arc<Mutex<Vec<(String, String, usize)>>>,
    pub key: zeroize::Zeroizing<[u8; 32]>,
    pub down: Arc<AtomicBool>,
}

fn at_of(n: u64) -> String { cl_crypto::time::to_iso(1_800_000_000_000 + n as i64 * 1_000) }

impl Fake {
    pub fn sid(i: usize) -> String { format!("s{i}") }
    pub fn cid(s: usize, c: usize) -> String { format!("s{s}c{c}") }

    pub fn new(servers: usize) -> Fake {
        let key = cl_crypto::blob::generate_file_key();
        let mut w = World::default();
        for s in 0..servers {
            w.servers.push(Self::sid(s));
            for c in 0..CHANNELS {
                let id = Self::cid(s, c);
                w.order.push(id.clone());
                w.chans.insert(id, (Self::sid(s), 0, Vec::new()));
            }
        }
        let f = Fake { world: Arc::new(Mutex::new(w)), reqs: Arc::new(Mutex::new(vec![])), key, down: Arc::new(AtomicBool::new(false)) };
        // standing unread: the user has not read the last 3 messages of the first channels of each server (a busy account), 50 deep history
        for s in 0..servers { for c in 0..STANDING_UNREAD_CHANNELS { for _ in 0..HISTORY.saturating_sub(1) { f.push_quiet(&Self::cid(s, c), "u9", "older chatter that is already read") } for _ in 0..3 { f.push(&Self::cid(s, c), "u9", "standing unread"); } } }
        f
    }

    fn make_row(&self, cid: &str, n: u64, user: &str, text: &str) -> Msg {
        let content = json!({ "type": "text", "text": text, "client_msg_id": format!("c-{n}") }).to_string();
        self.make_row_content(cid, n, user, &content)
    }

    fn make_row_content(&self, cid: &str, n: u64, user: &str, content: &str) -> Msg {
        use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
        let identity = cl_crypto::keys::generate_ed25519();
        let w = encrypt_channel_message(&self.key, cid, 1, content, ChannelSender { user_id: Some(user), device_id: Some("d9") }, &identity).unwrap();
        let id = format!("00000000-0000-4000-8000-{n:012}");
        let at = at_of(n);
        let row = json!({ "id": id, "kind": "message", "sender_device_id": "d9", "sender_user_id": user,
            "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()),
            "epoch": 1, "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64, "signature_b64": w.signature_b64, "created_at": at, "deleted": false });
        Msg { id, at, row }
    }

    /// A message that is already read (no unread count).
    fn push_quiet(&self, cid: &str, user: &str, text: &str) {
        let n = { let mut w = self.world.lock().unwrap(); w.seq += 1; w.seq };
        let m = self.make_row(cid, n, user, text);
        self.world.lock().unwrap().chans.get_mut(cid).unwrap().2.push(m);
    }

    /// A new message from someone else: counted unread.
    pub fn push(&self, cid: &str, user: &str, text: &str) -> String {
        let n = { let mut w = self.world.lock().unwrap(); w.seq += 1; w.seq };
        let m = self.make_row(cid, n, user, text);
        let id = m.id.clone();
        let mut w = self.world.lock().unwrap();
        let c = w.chans.get_mut(cid).unwrap();
        c.1 += 1;
        c.2.push(m);
        id
    }

    /// `n` already-read rows in a channel, then a minute passes (so later rows are old enough for a delta cursor to sit behind them).
    pub fn history(&self, cid: &str, n: usize) { for _ in 0..n { self.push_quiet(cid, "u9", "old chatter"); } self.world.lock().unwrap().seq += 60; }

    /// A counted row that is not a message (a reaction on `target`).
    pub fn push_reaction(&self, cid: &str, user: &str, target_client_id: &str) {
        let n = { let mut w = self.world.lock().unwrap(); w.seq += 1; w.seq };
        let content = json!({ "type": "reaction", "target_id": target_client_id, "emoji": "x", "action": "add" }).to_string();
        let m = self.make_row_content(cid, n, user, &content);
        let mut w = self.world.lock().unwrap();
        let c = w.chans.get_mut(cid).unwrap();
        c.1 += 1;
        c.2.push(m);
    }

    /// The user read the channel on another device.
    pub fn read_elsewhere(&self, cid: &str) { self.world.lock().unwrap().chans.get_mut(cid).unwrap().1 = 0; }

    pub fn with_unread_all(self) -> Self { self.world.lock().unwrap().unread_all = true; self }

    pub fn log(&self) -> Vec<(String, String, usize)> { self.reqs.lock().unwrap().clone() }
    pub fn clear(&self) { self.reqs.lock().unwrap().clear(); }

    /// Starts the HTTP fake and returns a signed-in engine on it, with the channel keys installed, servers and layouts cached (a phone that has
    /// been installed for a while), and the request log cleared.
    pub async fn engine(&self) -> Arc<Engine> {
        let world = self.world.clone();
        let reqs = self.reqs.clone();
        let down = self.down.clone();
        let key = self.key.clone();
        let port = serve(Arc::new(Mutex::new(vec![])), move |m, p, _| {
            if down.load(Ordering::SeqCst) { return (503, "{}".into()); }
            let (code, body) = route(&world, m, p);
            reqs.lock().unwrap().push((m.to_owned(), p.to_owned(), body.len()));
            (code, body)
        }).await;
        let _ = key;
        let e = engine_on(port);
        let chans: Vec<String> = self.world.lock().unwrap().order.clone();
        for cid in &chans {
            e.update_keyring(cid, |kr| kr.set(cid, 1, &cl_crypto::encoding::b64(&self.key[..]), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
        }
        e.refresh_servers().await.unwrap();
        for sv in e.servers().unwrap_or_default() { e.refresh_server_layout(&sv.server_id).await.unwrap(); let _ = e.refresh_roster(&sv.server_id, true).await; }
        tokio::time::sleep(Duration::from_millis(600)).await; // the key pulls refresh_servers spawned
        // The first sight of the standing unread is notified once, like a phone that has been installed a while.
        let _ = e.on_wake().await; let _ = e.take_notifications();
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.clear();
        e
    }
}

fn path_only(p: &str) -> (&str, &str) { match p.split_once('?') { Some((a, b)) => (a, b), None => (p, "") } }
fn qval<'a>(q: &'a str, k: &str) -> Option<&'a str> { q.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))) }

fn route(world: &Arc<Mutex<World>>, m: &str, p: &str) -> (u16, String) {
    if m != "GET" { return (200, "{}".into()); }
    let (path, q) = path_only(p);
    let path = path.strip_prefix("/v1").unwrap_or(path);
    let w = world.lock().unwrap();
    if w.fail_all { return (503, "{}".into()); }
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match segs.as_slice() {
        ["servers"] => (200, Value::Array(w.servers.iter().map(|s| json!({ "server_id": s, "name": format!("Server {s}"), "owner_user_id": "owner", "default_notification_level": "all", "icon_attachment": null })).collect()).to_string()),
        ["servers", sid, "categories"] => (200, Value::Array((0..3).map(|i| json!({ "category_id": format!("{sid}-cat{i}"), "name": format!("Category {i}"), "kind": "text", "position": i * 1000, "icon_name": null, "parent_category_id": null, "icon_emoji": null, "header_style": null, "header_color": null })).collect()).to_string()),
        ["servers", sid, "channels"] => (200, Value::Array(w.order.iter().filter(|c| w.chans[*c].0 == *sid).enumerate().map(|(i, c)| json!({
            "channel_id": c, "server_id": sid, "kind": "text", "name": format!("channel-{i}"), "topic": "A topic that is about as long as a real one tends to be", "category_id": format!("{sid}-cat{}", i % 3),
            "parent_category_id": format!("{sid}-cat{}", i % 3), "position": i * 1000, "icon_emoji": null, "icon_name": null, "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all",
            "can_start_call": true, "max_calls": 3, "member_limit": 0, "call_naming": { "locked": false, "starter_can_rename": true }, "created_at": "2026-01-01T00:00:00.000Z" })).collect::<Vec<_>>()).to_string()),
        ["servers", sid, "unread"] => (200, Value::Array(w.order.iter().filter(|c| w.chans[*c].0 == *sid).map(|c| json!({ "channel_id": c, "unread_count": w.chans[c].1 })).collect()).to_string()),
        ["servers", sid, "dividers"] => (200, Value::Array((0..2).map(|i| json!({ "divider_id": format!("{sid}-d{i}"), "label": format!("Divider {i}"), "position": i * 500, "parent_category_id": null, "style": "line" })).collect()).to_string()),
        ["servers", _sid, "members"] => (200, Value::Array((0..25).map(|i| json!({ "user_id": format!("u{i}"), "username": format!("user{i}"), "discriminator": i, "nickname": null, "avatar_url": format!("av{i}"), "status": "online", "on_mobile": false, "role_ids": ["r1"] })).collect()).to_string()),
        ["servers", _sid, "roles"] => (200, json!([{ "role_id": "r1", "name": "Member", "color": 0, "mentionable": false, "position": 1 }]).to_string()),
        ["unread"] if !w.unread_all => (404, "{}".into()),
        ["unread"] => (200, Value::Array(w.servers.iter().map(|s| json!({ "server_id": s, "channels": w.order.iter().filter(|c| w.chans[*c].0 == *s).map(|c| {
            let ch = &w.chans[c]; json!({ "channel_id": c, "unread_count": ch.1, "latest_at": if ch.1 > 0 { ch.2.last().map(|m| m.at.clone()) } else { None } }) }).collect::<Vec<_>>() })).collect()).to_string()),
        ["channels", cid, "messages"] => {
            let Some(c) = w.chans.get(*cid) else { return (404, "{}".into()) };
            let limit: usize = qval(q, "limit").and_then(|l| l.parse().ok()).unwrap_or(50);
            let msgs = &c.2;
            let rows: Vec<&Msg> = if let Some(after) = qval(q, "after_id") {
                let i = msgs.iter().position(|m| m.id == after).map(|i| i + 1).unwrap_or(0);
                msgs[i..].iter().take(limit).collect()
            } else if let Some(before) = qval(q, "before_id") {
                let i = msgs.iter().position(|m| m.id == before).unwrap_or(msgs.len());
                msgs[..i].iter().rev().take(limit).rev().collect()
            } else { msgs.iter().rev().take(limit).rev().collect() };
            (200, Value::Array(rows.into_iter().map(|m| m.row.clone()).collect()).to_string())
        }
        ["messages", "pull"] => (200, Value::Array(w.dm_envelopes.clone()).to_string()),
        ["conversations", "read-states"] => (200, "[]".into()),
        ["conversations"] => (200, "[]".into()),
        ["friends"] => (200, json!({ "accepted": [], "incoming": [], "outgoing": [], "blocked": [] }).to_string()),
        _ => (200, "[]".into()),
    }
}

// ── measurement helpers ────────────────────────────────────────────────────────────────────────────

pub(crate) fn shape(m: &str, p: &str) -> String { crate::bg_activity::route_shape(m, p) }

pub(crate) fn breakdown(log: &[(String, String, usize)]) -> (usize, usize, Vec<(String, usize, usize)>) {
    let mut by: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for (m, p, n) in log { let e = by.entry(shape(m, p)).or_default(); e.0 += 1; e.1 += n; }
    let mut v: Vec<_> = by.into_iter().map(|(k, (c, b))| (k, c, b)).collect();
    v.sort_by(|a, b| b.2.cmp(&a.2));
    (log.len(), log.iter().map(|x| x.2).sum(), v)
}

pub(crate) fn print_table(title: &str, log: &[(String, String, usize)]) {
    let (n, b, rows) = breakdown(log);
    eprintln!("\n== {title}: {n} requests, {:.1} KB of response bodies", b as f64 / 1024.0);
    for (k, c, by) in rows { eprintln!("   {c:>4} x {k:<46} {:>8.1} KB", by as f64 / 1024.0); }
}

async fn quiet(f: &Fake, ms: u64) {
    // Wait until no request has been made for `ms`.
    let mut last = f.log().len();
    loop { tokio::time::sleep(Duration::from_millis(ms)).await; let now = f.log().len(); if now == last { return } last = now; }
}

/// One wake pass on a phone whose account has one NEW message in a standing-unread channel, the rest standing.
async fn one_wake(servers: usize, label: &str) -> (usize, usize) {
    let f = Fake::new(servers);
    let e = f.engine().await;
    f.push(&Fake::cid(servers / 2, 0), "u9", "a brand new message");
    let began = std::time::Instant::now();
    let _ = e.on_wake().await;
    let notes = e.take_notifications();
    let took = began.elapsed();
    quiet(&f, 300).await;
    let log = f.log();
    print_table(&format!("WAKE ({label}, {servers} servers, 1 new message; notifications={}, {} ms)", notes.len(), took.as_millis()), &log);
    let (n, b, _) = breakdown(&log);
    assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("brand new"))), "the new message must notify");
    (n, b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn measure_one_wake_pass_1_10_30_servers() {
    for s in [1usize, 10, 30] { one_wake(s, "today's API").await; }
}

/// Foreground return after the gateway was paused: attention true + nudge + the socket's Open event.
async fn one_foreground(servers: usize) -> (usize, usize) {
    use cl_net::gateway::{ConnState, GatewayEvent};
    let f = Fake::new(servers);
    let e = f.engine().await;
    f.push(&Fake::cid(servers / 2, 0), "u9", "arrived while the app was away");
    e.set_attention(Some(false));
    let began = std::time::Instant::now();
    e.set_attention(Some(true));
    e.nudge();
    e.on_gateway_event(GatewayEvent::State(ConnState::Open));
    quiet(&f, 4_500).await; // the key prefetch waits 1.5-3.5 s before it starts
    let log = f.log();
    print_table(&format!("FOREGROUND RETURN ({servers} servers; {} ms to quiet)", began.elapsed().as_millis()), &log);
    let (n, b, _) = breakdown(&log);
    (n, b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn measure_one_foreground_return_1_10_30_servers() {
    for s in [1usize, 10, 30] { one_foreground(s).await; }
}

// ── reliability: what the new pass must still do, exactly ─────────────────────────────────────────

fn notified_ids(n: &[crate::push::PendingNotification]) -> Vec<(String, u32)> {
    // (channel / conversation id, new messages in this banner)
    n.iter().map(|x| (x.conversation_id.clone(), x.count)).collect()
}

async fn settle() { tokio::time::sleep(Duration::from_millis(250)).await; }

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_wake_pass_stays_small_as_servers_grow() {
    // requests = 1 (DMs) + 1 (friends) + S (counts) + 1 per counted channel (a delta page) + the one new message's roster/none (cached).
    for s in [1usize, 10, 30] {
        let (n, _) = one_wake(s, "after").await;
        let counted = s * STANDING_UNREAD_CHANNELS;
        assert!(n <= 2 + s + counted + 2, "S={s}: {n} requests, bound {}", 2 + s + counted + 2);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_the_cross_server_endpoint_a_wake_is_a_handful_of_requests_at_any_size() {
    for s in [1usize, 10, 30] {
        let f = Fake::new(s).with_unread_all();
        let e = f.engine().await;
        f.push(&Fake::cid(s / 2, 0), "u9", "a brand new message");
        let _ = e.on_wake().await;
        let notes = e.take_notifications();
        quiet(&f, 300).await;
        let log = f.log();
        print_table(&format!("WAKE with GET /unread ({s} servers, 1 new message)"), &log);
        assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("brand new"))), "the new message notifies");
        assert!(log.len() <= 6, "S={s}: {} requests: {log:?}", log.len());
        assert_eq!(log.iter().filter(|(_, p, _)| p.contains("/unread")).count(), 1, "one counts request for every server");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_without_the_endpoint_is_probed_once_and_the_pass_falls_back() {
    let f = Fake::new(3);
    let e = f.engine().await;
    f.push(&Fake::cid(1, 0), "u9", "after the fallback");
    let _ = e.on_wake().await;
    let notes = e.take_notifications();
    assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("after the fallback"))));
    f.clear();
    f.push(&Fake::cid(1, 0), "u9", "second wake");
    let _ = e.on_wake().await;
    let log = f.log();
    assert_eq!(log.iter().filter(|(_, p, _)| p == "/v1/unread?include_system=1").count(), 0, "the 404 is remembered for a day: {log:?}");
    assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text.contains("second wake"))));
}

/// Wakes at arbitrary moments around a stream of messages: every message that may notify is announced exactly once, and none is lost.
async fn stream_case(unread_all: bool, mentions_only_server: bool) {
    let servers = 3usize;
    let mut f = Fake::new(servers);
    if unread_all { f = f.with_unread_all(); }
    let e = f.engine().await;
    if mentions_only_server { e.set_server_notif_mode(&Fake::sid(1), crate::server_ext::NotifMode::Mentions).unwrap(); }
    // a tiny deterministic generator
    let mut x: u64 = 0x9E3779B97F4A7C15;
    let mut rnd = move |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x % n };
    let mut expected = 0u32;
    let mut announced = 0u32;
    for step in 0..60 {
        let burst = [1u64, 1, 1, 2, 5, 12][rnd(6) as usize];
        for _ in 0..burst {
            let (s, c) = (rnd(servers as u64) as usize, rnd(CHANNELS as u64) as usize);
            let mention = rnd(4) == 0;
            let text = if mention { format!("hey <@u:user-a:me> number {step}") } else { format!("chatter number {step}") };
            f.push(&Fake::cid(s, c), "u9", &text);
            if !(mentions_only_server && s == 1 && !mention) { expected += 1; }
        }
        match rnd(5) {
            0 => {}                                                   // this push is "lost": the next wake covers it
            1 => { let (a, b) = tokio::join!(e.on_wake(), e.on_wake()); let _ = (a, b); }   // duplicate wakes
            _ => { let _ = e.on_wake().await; }
        }
        announced += e.take_notifications().iter().map(|n| n.count).sum::<u32>();
        if rnd(7) == 0 { // the user reads a channel on another device
            let (s, c) = (rnd(servers as u64) as usize, rnd(CHANNELS as u64) as usize);
            f.read_elsewhere(&Fake::cid(s, c));
        }
    }
    // the final wake (the server always sends a trailing one after a burst)
    let _ = e.on_wake().await;
    announced += e.take_notifications().iter().map(|n| n.count).sum::<u32>();
    settle().await;
    announced += e.take_notifications().iter().map(|n| n.count).sum::<u32>();
    eprintln!("stream (unread_all={unread_all}, mentions_only_server={mentions_only_server}): expected {expected}, announced {announced}");
    assert!(announced >= expected, "LOST: {} notify-worthy message(s) never announced", expected - announced);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_lost_in_bursts_trickles_duplicates_and_lost_pushes() { stream_case(false, false).await; }
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_lost_in_a_stream_with_the_cross_server_endpoint() { stream_case(true, false).await; }
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mentions_only_server_still_announces_every_mention() { stream_case(true, true).await; }

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn read_on_another_device_then_the_same_number_of_new_messages_still_notifies() {
    // The case that sank "skip a channel whose count is unchanged": 1 message, notified; read on the desktop (the phone is not told);
    // 1 new message arrives. The count is 1 again. With and without the cross-server endpoint it must ring.
    for unread_all in [false, true] {
        let mut f = Fake::new(2);
        if unread_all { f = f.with_unread_all(); }
        let e = f.engine().await;
        let cid = Fake::cid(0, 5); // a channel with no standing unread
        f.push(&cid, "u9", "first");
        let _ = e.on_wake().await;
        assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text == "first")), "first rings");
        f.read_elsewhere(&cid);
        f.push(&cid, "u9", "second, same count as before");
        let _ = e.on_wake().await;
        let notes = e.take_notifications();
        assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("second"))), "unread_all={unread_all}: the second message must ring: {:?}", notified_ids(&notes));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_muted_channel_still_rings_for_a_mention_and_stays_quiet_otherwise() {
    let f = Fake::new(2).with_unread_all();
    let e = f.engine().await;
    let cid = Fake::cid(0, 5);
    e.set_server_notif_mode(&Fake::sid(0), crate::server_ext::NotifMode::None).unwrap();
    f.push(&cid, "u9", "just chatter");
    let _ = e.on_wake().await;
    assert!(e.take_notifications().iter().all(|n| n.lines.iter().all(|l| !l.text.contains("just chatter"))), "muted chatter is silent");
    f.push(&cid, "u9", "psst <@u:user-a:me>");
    let _ = e.on_wake().await;
    assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text.contains("psst"))), "a mention in a muted channel still rings (today's rule; the pass must not change it)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn no_network_then_network_returns_loses_nothing() {
    let f = Fake::new(3);
    let e = f.engine().await;
    f.push(&Fake::cid(2, 0), "u9", "sent while the phone had no network");
    f.down.store(true, Ordering::SeqCst);
    let r = e.on_wake().await;
    assert!(r.is_err() || e.take_notifications().is_empty(), "nothing to announce offline");
    assert!(!e.read_state_fresh(), "the pass says it could not finish (the platform looks again)");
    f.down.store(false, Ordering::SeqCst);
    let _ = e.on_wake().await;
    assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text.contains("no network"))), "delivered when the network came back");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_pass_cut_off_mid_way_loses_nothing_on_the_next() {
    // The process is killed (the task is dropped) at a moment inside the pass; the next wake still delivers each message exactly once.
    for cut_ms in [0u64, 15, 40, 90] {
        let f = Fake::new(4);
        let e = f.engine().await;
        let ids: Vec<String> = (0..4).map(|s| { f.push(&Fake::cid(s, 3), "u9", &format!("message in server {s}")); Fake::cid(s, 3) }).collect();
        let e2 = e.clone();
        let h = tokio::spawn(async move { let _ = e2.on_wake().await; });
        tokio::time::sleep(Duration::from_millis(cut_ms)).await;
        h.abort();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut announced = e.take_notifications().iter().map(|n| n.count).sum::<u32>();
        let _ = e.on_wake().await;
        announced += e.take_notifications().iter().map(|n| n.count).sum::<u32>();
        // each channel has 3 standing-unread-free rows: the 4 new messages are each announced once
        assert_eq!(announced as usize, ids.len(), "cut at {cut_ms} ms: every message exactly once");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn duplicate_wakes_run_at_most_two_passes() {
    let f = Fake::new(3).with_unread_all();
    let e = f.engine().await;
    f.push(&Fake::cid(1, 4), "u9", "one message, five pushes");
    let mut hs = vec![];
    for _ in 0..5 { let e = e.clone(); hs.push(tokio::spawn(async move { let _ = e.on_wake().await; })); }
    for h in hs { h.await.unwrap(); }
    let pulls = f.log().iter().filter(|(_, p, _)| p.contains("/messages/pull")).count();
    assert!(pulls <= 2, "five simultaneous wakes made {pulls} passes");
    let total: u32 = e.take_notifications().iter().map(|n| n.count).sum();
    assert_eq!(total, 1, "announced exactly once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ringing_call_is_not_queued_behind_a_wake_pass() {
    let f = Fake::new(2);
    let e = f.engine().await;
    // hold the wake pass's gate, as a long pass would
    let fl = crate::wake_pass::flight_for_tests(&e);
    let _held = fl.gate.lock().await;
    let began = std::time::Instant::now();
    let r = e.on_push_call("no-such-call").await;
    assert!(r.is_none());
    assert!(began.elapsed() < Duration::from_secs(4), "the call path did not wait for the pass: {:?}", began.elapsed());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_standing_unread_channel_is_read_with_a_delta_page_not_the_newest_hundred_rows() {
    // Two counted channels: s0c0 gets a new message (its count moves: it is judged again from its newest page, as before), s0c1 stands
    // unchanged (no latest_at on today's API, so it cannot be skipped, but it is a delta page of a few rows, not a 100-row page).
    let f = Fake::new(1);
    let e = f.engine().await;
    f.push(&Fake::cid(0, 0), "u9", "a new one");
    f.clear();
    let _ = e.on_wake().await;
    let notes = e.take_notifications();
    assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("a new one"))));
    let log = f.log();
    let standing: Vec<_> = log.iter().filter(|(_, p, _)| p.contains("/channels/s0c1/messages")).collect();
    assert_eq!(standing.len(), 1);
    assert!(standing[0].1.contains("after_id="), "a delta page: {:?}", standing[0].1);
    assert!(standing[0].2 < 8_000, "delta bytes {}", standing[0].2);
}

fn local_unread(e: &Engine, sid: &str, cid: &str) -> u32 { e.server_layout(sid).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == cid)).map(|c| c.unread).unwrap() }

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_counted_reaction_is_lowered_once_and_does_not_come_back_as_a_phantom_badge_on_later_wakes() {
    for unread_all in [false, true] {
        let mut f = Fake::new(1);
        if unread_all { f = f.with_unread_all(); }
        let e = f.engine().await;
        let (sid, cid) = (Fake::sid(0), Fake::cid(0, 5));
        f.history(&cid, 4);
        f.push(&cid, "u9", "a real message");
        let target = format!("c-{}", f.world.lock().unwrap().seq);
        f.push_reaction(&cid, "u9", &target);
        let _ = e.on_wake().await;
        let _ = e.take_notifications();
        assert_eq!(local_unread(&e, &sid, &cid), 1, "unread_all={unread_all}: the server counts 2 rows, one is a reaction: shown 1");
        f.clear();
        let _ = e.on_wake().await;
        assert_eq!(local_unread(&e, &sid, &cid), 1, "unread_all={unread_all}: the next wake must not bring the phantom back");
        let newest_pages = f.log().iter().filter(|(_, p, _)| p.contains("/channels/") && p.contains("/messages") && !p.contains("after_id=")).count();
        assert_eq!(newest_pages, 0, "unread_all={unread_all}: no newest-page re-read for a channel already judged at this count: {:?}", f.log());
        // a real message after the judged state counts and rings
        f.push(&cid, "u9", "and now a second real message");
        let _ = e.on_wake().await;
        let notes = e.take_notifications();
        assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("second real"))), "unread_all={unread_all}: rings");
        assert_eq!(local_unread(&e, &sid, &cid), 2);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_judged_count_never_hides_new_messages_when_the_raw_count_happens_to_repeat() {
    // raw 2 = [message, reaction] judged real 1. Read elsewhere (the phone is not told), then [message, reaction] again: raw 2 again.
    // The memo says real 1; the new message must still ring and count.
    for unread_all in [false, true] {
        let mut f = Fake::new(1);
        if unread_all { f = f.with_unread_all(); }
        let e = f.engine().await;
        let (sid, cid) = (Fake::sid(0), Fake::cid(0, 5));
        f.history(&cid, 4);
        f.push(&cid, "u9", "first");
        let t1 = format!("c-{}", f.world.lock().unwrap().seq);
        f.push_reaction(&cid, "u9", &t1);
        let _ = e.on_wake().await;
        assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text == "first")));
        f.read_elsewhere(&cid);
        f.push(&cid, "u9", "second");
        let t2 = format!("c-{}", f.world.lock().unwrap().seq);
        f.push_reaction(&cid, "u9", &t2);
        let _ = e.on_wake().await;
        let notes = e.take_notifications();
        assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text == "second")), "unread_all={unread_all}: second must ring: {:?}", notified_ids(&notes));
        assert!(local_unread(&e, &sid, &cid) >= 1, "unread_all={unread_all}");
    }
}


#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_message_in_a_judged_channel_is_read_as_a_delta_and_judged_from_the_new_rows_alone() {
    for unread_all in [false, true] {
        let mut f = Fake::new(1);
        if unread_all { f = f.with_unread_all(); }
        let e = f.engine().await;
        let (sid, cid) = (Fake::sid(0), Fake::cid(0, 5));
        f.history(&cid, 60);                       // a channel with real history: the newest page would be 60+ rows
        f.push(&cid, "u9", "first");
        let _ = e.on_wake().await;                 // first sight: judged from the newest page (a memo is written)
        assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text == "first")));
        f.clear();
        f.push(&cid, "u9", "second, a plain new message");
        let _ = e.on_wake().await;
        let notes = e.take_notifications();
        assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("second"))), "unread_all={unread_all}: rings");
        assert_eq!(local_unread(&e, &sid, &cid), 2, "unread_all={unread_all}");
        let pages: Vec<_> = f.log().into_iter().filter(|(_, p, _)| p.contains(&format!("/channels/{cid}/messages"))).collect();
        assert!(pages.iter().all(|(_, p, _)| p.contains("after_id=")), "unread_all={unread_all}: only delta pages, never the newest 100 rows again: {pages:?}");
        assert!(pages.iter().map(|x| x.2).sum::<usize>() < 12_000, "unread_all={unread_all}: bytes {:?}", pages.iter().map(|x| x.2).sum::<usize>());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reaction_that_arrives_after_a_judged_state_is_lowered_from_the_delta_without_the_newest_page() {
    let f = Fake::new(1);
    let e = f.engine().await;
    let (sid, cid) = (Fake::sid(0), Fake::cid(0, 5));
    f.history(&cid, 60);
    f.push(&cid, "u9", "a real message");
    let target = format!("c-{}", f.world.lock().unwrap().seq);
    let _ = e.on_wake().await;
    let _ = e.take_notifications();
    assert_eq!(local_unread(&e, &sid, &cid), 1);
    f.clear();
    f.push_reaction(&cid, "u9", &target);          // the server counts it: raw 2, real still 1
    let _ = e.on_wake().await;
    assert_eq!(local_unread(&e, &sid, &cid), 1, "the reaction is a ghost: lowered without reading the newest page");
    let newest = f.log().iter().filter(|(_, p, _)| p.contains("/channels/") && p.contains("/messages") && !p.contains("after_id=")).count();
    assert_eq!(newest, 0, "{:?}", f.log());
    f.push(&cid, "u9", "and a real second one");
    let _ = e.on_wake().await;
    assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text.contains("real second"))));
    assert_eq!(local_unread(&e, &sid, &cid), 2);
}

// ── bg-wake-4: what a BACKGROUNDED phone does on a nudge / an OS socket cut / a server-list refresh ───────────────────────

fn go_background(e: &Engine) { e.bg_gate.store(true, Ordering::SeqCst); e.set_attention(Some(false)); }

fn screen_only(log: &[(String, String, usize)]) -> Vec<String> {
    log.iter().filter(|(_, p, _)| ["/categories", "/dividers", "/viewers", "channel-keys/pending", "/members", "/roles", "key-epochs", "pinned-epochs"].iter().any(|n| p.contains(n)) || p.ends_with("/channels") || p.contains("/channels?"))
        .map(|(m, p, _)| format!("{m} {p}")).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backgrounded_nudge_is_one_cheap_wake_pass_not_the_foreground_sweep() {
    let f = Fake::new(10).with_unread_all();
    let e = f.engine().await;
    go_background(&e);
    f.push(&Fake::cid(5, 0), "u9", "while the network was out");
    f.clear();
    e.nudge();
    quiet(&f, 600).await;
    let log = f.log();
    print_table("BACKGROUNDED NUDGE (10 servers, 1 new message)", &log);
    assert!(log.len() <= 8 + crate::wake_pass::WAKE_SERVE_MAX_SERVERS, "{} requests: {log:?}", log.len());
    assert!(screen_only(&log).is_empty(), "screen-only / key-serving reads in the background: {:?}", screen_only(&log));
    assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text.contains("network was out"))), "and the message still notifies");
    // a second nudge inside 30 s is ignored (a flapping network is not a wake storm)
    f.clear();
    e.nudge();
    quiet(&f, 400).await;
    assert!(f.log().iter().all(|(_, p, _)| !p.contains("unread")), "{:?}", f.log());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backgrounded_socket_open_runs_the_wake_pass_only() {
    use cl_net::gateway::{ConnState, GatewayEvent};
    let f = Fake::new(10).with_unread_all();
    let e = f.engine().await;
    go_background(&e);
    f.push(&Fake::cid(3, 0), "u9", "arrived during the cut");
    f.clear();
    e.on_gateway_event(GatewayEvent::State(ConnState::Open));
    quiet(&f, 800).await;
    let log = f.log();
    print_table("BACKGROUNDED SOCKET OPEN (10 servers, 1 new message)", &log);
    assert!(log.len() <= 10 + crate::wake_pass::WAKE_SERVE_MAX_SERVERS, "{} requests: {log:?}", log.len());
    assert!(screen_only(&log).is_empty(), "{:?}", screen_only(&log));
    assert!(!log.iter().any(|(_, p, _)| p.ends_with("/servers")), "no server-list read (it spawned a key pull + serve pass per server)");
    assert!(e.take_notifications().iter().any(|n| n.lines.iter().any(|l| l.text.contains("during the cut"))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backgrounded_server_list_refresh_spawns_no_key_pull_or_serve_pass() {
    let f = Fake::new(6);
    let e = f.engine().await;
    go_background(&e);
    f.clear();
    e.refresh_servers().await.unwrap();
    quiet(&f, 500).await;
    assert!(screen_only(&f.log()).is_empty(), "{:?}", screen_only(&f.log()));
    // control: in the foreground the same call still does (keys distributed while away are pulled)
    e.set_attention(Some(true));
    f.clear();
    e.refresh_servers().await.unwrap();
    quiet(&f, 500).await;
    assert!(f.log().iter().any(|(_, p, _)| p.contains("channel-keys/pending")), "{:?}", f.log());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_judged_ghost_only_channel_is_not_a_delivery_gap_on_a_nudge() {
    // raw 1 = a reaction row only (real 0), judged once: the phone shows 0 while the server counts 1. The nudge used to log
    // "the server counted 1 new message(s) but this phone showed 0" and raise the badge back, every time.
    let f = Fake::new(1);
    let e = f.engine().await;
    let (sid, cid) = (Fake::sid(0), Fake::cid(0, 5));
    f.history(&cid, 4);
    f.push(&cid, "u9", "m");
    let t = format!("c-{}", f.world.lock().unwrap().seq);
    let _ = e.on_wake().await;
    let _ = e.take_notifications();
    f.read_elsewhere(&cid);
    let _ = e.on_wake().await;               // observes 0: memo dropped
    f.push_reaction(&cid, "u9", &t);          // raw 1, real 0
    let _ = e.on_wake().await;
    assert_eq!(local_unread(&e, &sid, &cid), 0, "judged: a reaction is not a message");
    f.clear();
    e.reconcile_delivery("nudge").await;
    assert!(!f.log().iter().any(|(_, p, _)| p.contains("/channels/") && p.contains("/messages")), "a judged ghost is not pulled again by a nudge: {:?}", f.log());
    assert_eq!(local_unread(&e, &sid, &cid), 0, "and the badge is not raised back");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_that_waits_for_a_key_pulls_pending_keys_once_not_on_every_wake() {
    let f = Fake::new(2).with_unread_all();
    let e = f.engine().await;
    let cid = Fake::cid(1, 5);
    e.update_keyring(&cid, |kr| *kr = cl_crypto::channel::keyring::ChannelKeyring::new()).unwrap();
    f.push(&cid, "u9", "no key yet");
    f.clear();
    let _ = e.on_wake().await;
    let pulls = |f: &Fake| f.log().iter().filter(|(_, p, _)| p.contains("channel-keys/pending")).count();
    assert_eq!(pulls(&f), 1, "one pending-key pull for the server that has a waiting message: {:?}", f.log());
    f.push(&cid, "u9", "still no key");
    let _ = e.on_wake().await;
    assert_eq!(pulls(&f), 1, "not again inside 5 minutes");
    f.clear();
    let quiet_server = Fake::cid(0, 5);
    f.push(&quiet_server, "u9", "fine, key held");
    let _ = e.on_wake().await;
    assert_eq!(pulls(&f), 0, "a server whose messages decrypt never pulls keys");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backgrounded_read_state_refresh_is_the_cheap_scan_not_a_layout_read_per_server() {
    // Android calls this after every wake whose pass could not finish; it used to read every server's counts (+ its layout when 15 min old).
    let f = Fake::new(10).with_unread_all();
    let e = f.engine().await;
    go_background(&e);
    // the cached layouts are old: a foreground refresh would re-read every one of them
    for i in 0..10 { e.with_store(|s| cl_store::repo::meta_set(s.conn(), &format!("layout_full_at:{}", Fake::sid(i)), "0").unwrap()); }
    f.clear();
    let ok = e.refresh_read_state().await;
    quiet(&f, 300).await;
    let log = f.log();
    assert!(ok, "{log:?}");
    assert!(log.len() <= 5, "{} requests: {log:?}", log.len());
    assert!(screen_only(&log).is_empty(), "{:?}", screen_only(&log));
}

// ── ios-notif-regress: the PRODUCTION background condition (bg_gate on, app told it is off screen) ──────────────
// Every test above runs with `bg_gate` off (`cfg!(test)`), so none of them ran the `backgrounded()` branches bg-wake-4 added.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backgrounded_wake_announces_a_channel_message_promptly() {
    for unread_all in [false, true] {
        let mut f = Fake::new(2);
        if unread_all { f = f.with_unread_all(); }
        let e = f.engine().await;
        go_background(&e);
        let cid = Fake::cid(1, 5);
        f.push(&cid, "u9", "hello from a server");
        let t0 = std::time::Instant::now();
        let _ = tokio::time::timeout(Duration::from_secs(20), e.on_wake()).await.expect("the wake pass must finish");
        let notes = e.take_notifications();
        assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("hello from a server"))), "unread_all={unread_all}: backgrounded channel wake must ring: {:?}", notified_ids(&notes));
        assert!(t0.elapsed() < Duration::from_secs(5), "took {:?}", t0.elapsed());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backgrounded_nudge_and_a_wake_together_still_announce_once() {
    let f = Fake::new(2).with_unread_all();
    let e = f.engine().await;
    go_background(&e);
    let cid = Fake::cid(0, 5);
    f.push(&cid, "u9", "one banner please");
    e.nudge();
    let (a, b) = tokio::join!(e.on_wake(), e.on_wake());
    let _ = (a, b);
    let mut all = e.take_notifications();
    all.extend(e.take_notifications());
    let n = all.iter().filter(|n| n.lines.iter().any(|l| l.text.contains("one banner"))).count();
    assert_eq!(n, 1, "exactly one banner: {:?}", notified_ids(&all));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_push_wake_is_not_stuck_behind_a_stale_backgrounded_pass() {
    // ios-notif-regress: a pass a backgrounded nudge / socket open started, then iOS suspended, still holds the single-flight gate when the
    // push wakes the process. The push must run its own pass and ring promptly (before: it queued behind the stale pass for as long as it lasted).
    let f = Fake::new(2).with_unread_all();
    let e = f.engine().await;
    go_background(&e);
    let fl = crate::wake_pass::flight_for_tests(&e);
    let _stale = fl.gate.lock().await;
    f.push(&Fake::cid(1, 5), "u9", "behind a stale pass");
    let t0 = std::time::Instant::now();
    let _ = tokio::time::timeout(Duration::from_secs(12), e.on_wake()).await.expect("the push wake must not wait for the stale pass");
    let notes = e.take_notifications();
    assert!(notes.iter().any(|n| n.lines.iter().any(|l| l.text.contains("behind a stale"))), "rings: {:?}", notified_ids(&notes));
    assert!(t0.elapsed() < Duration::from_secs(8), "took {:?}", t0.elapsed());
}

// ── channel-keys-slow: a woken background phone answers other members' open key requests, bounded ─────────────────────

fn pending_gets(log: &[(String, String, usize)]) -> usize { log.iter().filter(|(m, p, _)| m == "GET" && p.contains("key-requests/pending")).count() }

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_backgrounded_holder_looks_at_open_key_requests_on_its_next_wake_and_the_cost_is_bounded() {
    let f = Fake::new(10).with_unread_all();
    let e = f.engine().await;
    go_background(&e);
    f.push(&Fake::cid(5, 0), "u9", "wake me");
    f.clear();
    e.nudge();
    quiet(&f, 800).await;
    let n = pending_gets(&f.log());
    assert!(n >= 1, "a woken holder lists the open requests: {:?}", f.log());
    assert!(n <= crate::wake_pass::WAKE_SERVE_MAX_SERVERS, "bounded per wake: {n} lists");
    // The wake itself stays as small as bg-wake-4 made it (the serve passes are the only addition).
    assert!(f.log().len() <= 8 + crate::wake_pass::WAKE_SERVE_MAX_SERVERS, "{} requests: {:?}", f.log().len(), f.log());
    // A server is not looked at again inside the interval: next wakes cover the other servers, then nothing.
    let mut total = n;
    for _ in 0..4 {
        e.last_bg_nudge.store(0, Ordering::Relaxed);
        f.clear();
        e.nudge();
        quiet(&f, 600).await;
        total += pending_gets(&f.log());
    }
    assert_eq!(total, 10, "each of the 10 servers once in the interval, never more");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_holding_no_key_in_a_server_never_lists_its_key_requests_on_a_wake() {
    let f = Fake::new(4).with_unread_all();
    let e = f.engine().await;
    for s in 0..4 { for c in e.server_layout(&Fake::sid(s)).map(|l| l.channels).unwrap_or_default() { let _ = e.update_keyring(&c.channel_id, |kr| { kr.discard(&c.channel_id, 1); }); } }
    go_background(&e);
    f.push(&Fake::cid(1, 0), "u9", "x");
    f.clear();
    e.nudge();
    quiet(&f, 800).await;
    assert_eq!(pending_gets(&f.log()), 0, "{:?}", f.log());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_foreground_wake_does_not_add_the_background_serve_pass() {
    let f = Fake::new(3).with_unread_all();
    let e = f.engine().await;
    
    e.bg_gate.store(true, Ordering::SeqCst);
    e.set_attention(Some(true));
    f.clear();
    let _ = e.wake_coalesced().await;
    quiet(&f, 600).await;
    assert_eq!(pending_gets(&f.log()), 0, "foreground serves by event / timer, not from the wake: {:?}", f.log());
}
