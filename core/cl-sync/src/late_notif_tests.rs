//! late-notif: a late wake must not announce a message that another device may have read; a recent message still rings; reads made while
//! the socket was down are reported. The server is a tiny HTTP fake whose `GET /conversations/read-states` and `POST /conversations/:id/read`
//! behave as the test says (503 = "the read-state refresh failed", 404 = an older server).
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

use cl_store::repo;

use crate::engine::Engine;
use crate::key_pacing::tests::{engine_on, serve};

struct Srv { states: Arc<AtomicU16>, read_post: Arc<AtomicU16>, cursor: Arc<Mutex<Option<String>>>, log: Arc<Mutex<Vec<String>>> }

async fn engine() -> (Arc<Engine>, Srv) {
    let states = Arc::new(AtomicU16::new(200));
    let read_post = Arc::new(AtomicU16::new(200));
    let cursor: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let log = Arc::new(Mutex::new(vec![]));
    let (s, r, c) = (states.clone(), read_post.clone(), cursor.clone());
    let port = serve(log.clone(), move |m, p, _| {
        let path = p.strip_prefix("/v1").unwrap_or(p);
        if m == "GET" && path == "/conversations/read-states" {
            let code = s.load(Ordering::SeqCst);
            if code != 200 { return (code, "{}".into()); }
            return (200, match c.lock().unwrap().clone() { Some(at) => format!("[{{\"conversation_id\":\"dm1\",\"last_read_at\":\"{at}\"}}]"), None => "[]".into() });
        }
        if m == "POST" && path.starts_with("/conversations/") && path.ends_with("/read") { let code = r.load(Ordering::SeqCst); return (code, "{\"last_read_at\":null}".into()); }
        if path == "/friends" { return (200, "{\"accepted\":[],\"incoming\":[],\"outgoing\":[],\"blocked\":[]}".into()); }
        (200, "[]".into())
    }).await;
    let e = engine_on(port);
    let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 7_200_000);
    e.with_store(|st| repo::upsert_conversation(st.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
    (e, Srv { states, read_post, cursor, log })
}

fn put(e: &Engine, id: &str, ago_ms: i64) {
    let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - ago_ms);
    e.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
        id: id.into(), conversation_id: "dm1".into(), author_user_id: Some("u2".into()), author_device_id: Some("d".into()), kind: "text".into(), content_json: "{}".into(),
        body_text: Some("hello".into()), sent_at: at.clone(), order_at: at, status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
    }).unwrap());
}

fn rings(n: &[crate::push::PendingNotification]) -> bool { n.iter().any(|x| x.conversation_id == "dm1") }

/// (a) The phone slept; an hour-old message arrives with a LATE wake; the user read it on the desktop; the read-state refresh fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_wake_with_a_failed_read_state_refresh_does_not_ring_for_an_old_message() {
    let (e, srv) = engine().await;
    put(&e, "m1", 3_600_000);
    srv.states.store(503, Ordering::SeqCst);
    // BEFORE the fix: no gate (what the old code did).
    e.stale_unverified_ms.store(i64::MAX, Ordering::Relaxed);
    let _ = e.on_wake().await;
    assert!(!e.read_state_fresh(), "the refresh failed");
    // (take on a clone of the state: the old behaviour rings)
    let old_behaviour = e.take_notifications();
    assert!(rings(&old_behaviour), "before the fix: an hour-old message read elsewhere rang");
    // AFTER the fix: same situation, gate at its real value.
    let (e, srv) = engine().await;
    put(&e, "m1", 3_600_000);
    srv.states.store(503, Ordering::SeqCst);
    let _ = e.on_wake().await;
    assert!(!rings(&e.take_notifications()), "after the fix: withheld while the cursors are unverified");
    // The refresh later succeeds and the message really is unread: it DOES ring (late but real).
    srv.states.store(200, Ordering::SeqCst);
    let _ = e.on_wake().await;
    assert!(rings(&e.take_notifications()), "verified and unread: rings");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn when_the_refresh_later_succeeds_and_the_desktop_read_it_nothing_rings() {
    let (e, srv) = engine().await;
    put(&e, "m1", 3_600_000);
    srv.states.store(503, Ordering::SeqCst);
    let _ = e.on_wake().await;
    assert!(!rings(&e.take_notifications()));
    *srv.cursor.lock().unwrap() = Some(cl_crypto::time::to_iso(cl_net::api::now_ms() - 600_000));
    srv.states.store(200, Ordering::SeqCst);
    let _ = e.on_wake().await;
    assert!(!rings(&e.take_notifications()), "read on the desktop: never rings");
    assert!(!e.still_unread("dm1"), "and its banner would be withdrawn");
}

/// (c) The "within a minute" reliability: a recent message rings promptly even when the refresh fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recent_message_still_rings_when_the_refresh_fails() {
    let (e, srv) = engine().await;
    put(&e, "m1", 20_000);
    srv.states.store(503, Ordering::SeqCst);
    let began = std::time::Instant::now();
    let _ = e.on_wake().await;
    let n = e.take_notifications();
    assert!(rings(&n), "recent (20 s old) + unverified: rings at once");
    assert!(began.elapsed() < std::time::Duration::from_secs(5));
    // and just under / over the 10 minute bound
    let (e, srv) = engine().await;
    put(&e, "m1", 9 * 60_000);
    srv.states.store(503, Ordering::SeqCst);
    let _ = e.on_wake().await;
    assert!(rings(&e.take_notifications()), "9 minutes: rings");
    let (e, srv) = engine().await;
    put(&e, "m1", 11 * 60_000);
    srv.states.store(503, Ordering::SeqCst);
    let _ = e.on_wake().await;
    assert!(!rings(&e.take_notifications()), "11 minutes: withheld");
}

/// (b) The last-moment check every platform makes before it posts: the core's `still_unread` flips the moment the chat is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn still_unread_flips_between_building_a_banner_and_posting_it() {
    let (e, _srv) = engine().await;
    put(&e, "m1", 5_000);
    let items = e.take_notifications();
    assert!(rings(&items));
    assert!(e.still_unread("dm1"), "unread when built");
    e.mark_read("dm1").unwrap(); // the user opens the chat before the platform posts
    assert!(!e.still_unread("dm1"), "read by the time it would post: the platform drops it");
}

/// Reads made while the socket is down are queued and reported over REST; an ack drops them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_made_while_the_socket_is_down_is_reported_over_rest() {
    let (e, srv) = engine().await;
    put(&e, "m1", 5_000);
    e.mark_read("dm1").unwrap(); // socket down: queued and a flush is spawned
    for _ in 0..50 { if e.pending_reads().is_empty() { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
    assert!(e.pending_reads().is_empty(), "acked: forgotten");
    assert!(srv.log.lock().unwrap().iter().any(|l| l.starts_with("POST") && l.contains("/conversations/dm1/read")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreachable_server_keeps_the_queue_and_a_404_drops_it_and_is_remembered() {
    let (e, srv) = engine().await;
    put(&e, "m1", 5_000);
    srv.read_post.store(503, Ordering::SeqCst);
    e.mark_read("dm1").unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    e.flush_pending_reads().await;
    assert_eq!(e.pending_reads().len(), 1, "a 503 keeps it for the next connect / wake");
    srv.read_post.store(404, Ordering::SeqCst); // an older server
    e.flush_pending_reads().await;
    assert!(e.pending_reads().is_empty(), "no route: today's best-effort behaviour, nothing queued forever");
    put(&e, "m2", 1_000);
    e.mark_read("dm1").unwrap();
    assert!(e.pending_reads().is_empty(), "and it is not queued again for a day");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_the_socket_open_the_event_is_the_report_and_nothing_is_queued() {
    let (e, _srv) = engine().await;
    e.on_gateway_event(cl_net::gateway::GatewayEvent::State(cl_net::gateway::ConnState::Open));
    put(&e, "m1", 5_000);
    e.mark_read("dm1").unwrap();
    assert!(e.pending_reads().is_empty());
}

// ── item 7: the desktop is in use, so a wake pass posts nothing ───────────────────────────────────

/// A fake whose `GET /messages/pull` answers with `X-Attentive-Elsewhere` as the test says. (The shared `serve` helper cannot set headers, so this
/// is a tiny dedicated server.)
async fn serve_with_attention(att: Arc<std::sync::Mutex<Option<&'static str>>>) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let att = att.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let extra = if m == "GET" && p.contains("/messages/pull") { att.lock().unwrap().map(|v| format!("X-Attentive-Elsewhere: {v}\r\n")).unwrap_or_default() } else { String::new() };
                let body = if p.contains("/friends") { "{\"accepted\":[],\"incoming\":[],\"outgoing\":[],\"blocked\":[]}" } else { "[]" };
                let _ = sock.write_all(format!("HTTP/1.1 200 X\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    port
}

async fn att_engine(att: Arc<std::sync::Mutex<Option<&'static str>>>) -> Arc<Engine> {
    let e = engine_on(serve_with_attention(att).await);
    let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 7_200_000);
    e.with_store(|st| repo::upsert_conversation(st.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
    e
}

/// (a) BEFORE: no gate in the phone (an older server never says anything = the same as the old phone): the wake rings for the held DM.
/// AFTER: the server says the desktop is attentive: nothing rings and nothing is consumed; when it says no, the same message rings.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wake_pass_posts_nothing_while_the_desktop_is_attentive_and_everything_once_it_is_not() {
    // BEFORE (the production behaviour): the server does not answer.
    let att = Arc::new(Mutex::new(None));
    let e = att_engine(att.clone()).await;
    put(&e, "m1", 30_000);
    let _ = e.on_wake().await;
    assert!(rings(&e.take_notifications()), "before / old server: an unrelated wake rings for the DM the desktop was holding");
    // AFTER: the desktop is attentive.
    let att = Arc::new(Mutex::new(Some("1")));
    let e = att_engine(att.clone()).await;
    put(&e, "m1", 30_000);
    let _ = e.on_wake().await;
    assert!(e.api.attentive_elsewhere_since().is_some(), "the pull carried the answer");
    assert!(!rings(&e.take_notifications()), "desktop attentive: the wake posts nothing");
    assert!(!rings(&e.take_notifications()), "and asking again changes nothing");
    // The user walked away: the next wake pass (the server's escalation) finds the message still unnotified.
    *att.lock().unwrap() = Some("0");
    let _ = e.on_wake().await;
    assert!(rings(&e.take_notifications()), "attention lapsed: the held DM rings now (it was left unconsumed)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gate_fails_open_and_does_not_apply_to_the_foreground_app() {
    // No answer in this pass (a failed or old server): notify.
    let att = Arc::new(Mutex::new(Some("1")));
    let e = att_engine(att.clone()).await;
    put(&e, "m1", 30_000);
    let _ = e.on_wake().await;
    assert!(!rings(&e.take_notifications()));
    // A new pass begins with the answer forgotten; the server cannot answer this time: fail open.
    *att.lock().unwrap() = None;
    let _ = e.on_wake().await;
    assert!(rings(&e.take_notifications()), "no answer: fail open");
    // The foreground app (no recent wake pass, not backgrounded) is never gated by an old answer.
    let att = Arc::new(Mutex::new(Some("1")));
    let e = att_engine(att.clone()).await;
    let _ = e.refresh_read_state().await;
    let _ = e.api.request::<serde_json::Value>(cl_net::reqwest::Method::GET, "/messages/pull", None::<&()>, true).await;
    put(&e, "m1", 30_000);
    assert!(rings(&e.take_notifications()), "app in the foreground, no wake pass: not gated");
}

/// The read-elsewhere clear (item 6) and anything else that is not a message wake can never be a trigger that posts notifications.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_sync_posts_nothing_and_consumes_nothing() {
    let att = Arc::new(Mutex::new(Some("0")));
    let e = att_engine(att).await;
    put(&e, "m1", 30_000);
    e.flush_pending_reads().await;
    let _ = e.refresh_read_state().await;
    assert!(rings(&e.take_notifications()), "the held message is still there for the next real wake: read_sync consumed nothing");
}
