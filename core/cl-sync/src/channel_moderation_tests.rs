//! Slowmode + age-restricted channels: the pure rules from `packages/shared/channel-settings.ts` and desktop
//! `utils/channelModeration.ts` / `pendingSend.ts` (cases mirror `channelModeration.test.ts`), and the engine against a
//! FAKE of the API routes with the exact bodies of monorepo `origin/main` (`channels.service.ts` list rows,
//! `channel-messages.service.ts` 429 `SLOWMODE_ACTIVE`, `age-gate.service.ts` 403 `AGE_RESTRICTED_UNCONFIRMED`,
//! `age-gate.controller.ts`), including a server that predates the feature. No real Cipherline host.
use super::*;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn api(status: u16, code: Option<&str>, retry: Option<u64>) -> NetError {
    NetError::Api { status, message: "m".into(), code: code.map(Into::into), retry_after: retry }
}

#[test]
fn the_ladder_and_its_labels_match_the_shared_package() {
    assert_eq!(SLOWMODE_OPTIONS_SECONDS, [0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600]);
    let labels: Vec<String> = SLOWMODE_OPTIONS_SECONDS.iter().map(|s| slowmode_label(*s)).collect();
    assert_eq!(labels, ["Off", "5 seconds", "10 seconds", "15 seconds", "30 seconds", "1 minute", "2 minutes", "5 minutes", "10 minutes", "15 minutes", "30 minutes", "1 hour", "2 hours", "6 hours"]);
    assert_eq!(slowmode_label(1), "1 second");
    let short: Vec<String> = [0, 5, 60, 120, 3600, 21600].iter().map(|s| slowmode_short(*s)).collect();
    assert_eq!(short, ["Off", "5s", "1m", "2m", "1h", "6h"]);
    assert!(is_valid_slowmode_seconds(0) && is_valid_slowmode_seconds(21600));
    assert!(!is_valid_slowmode_seconds(7) && !is_valid_slowmode_seconds(86400));
}

#[test]
fn countdown_rounds_up_like_desktop() {
    assert_eq!(format_countdown(0), "0:00");
    assert_eq!(format_countdown(1), "0:01");
    assert_eq!(format_countdown(22_400), "0:23");
    assert_eq!(format_countdown(23_000), "0:23");
    assert_eq!(format_countdown(725_000), "12:05");
    assert_eq!(format_countdown(3_720_000), "1:02:00");
    assert_eq!(format_countdown(21_600_000), "6:00:00");
}

#[test]
fn moderators_are_exempt_by_manage_messages_or_manage_channels() {
    assert!(!is_slowmode_exempt(0));
    assert!(!is_slowmode_exempt(bits::SEND_MESSAGES | bits::VIEW_CHANNEL));
    assert!(is_slowmode_exempt(bits::MANAGE_MESSAGES));
    assert!(is_slowmode_exempt(bits::MANAGE_CHANNELS));
    let ch = |perms: u64, kind: &str| Channel { kind: kind.into(), slowmode_seconds: 30, my_permissions: perms.to_string(), ..Default::default() };
    assert_eq!(effective_slowmode(&ch(bits::SEND_MESSAGES, "text")), 30);
    assert_eq!(effective_slowmode(&ch(bits::MANAGE_MESSAGES, "text")), 0);
    assert_eq!(effective_slowmode(&ch(bits::SEND_MESSAGES, "huddle")), 0, "text channels only");
}

#[test]
fn the_gate_is_restricted_and_not_confirmed() {
    let ch = |r: bool, c: Option<bool>| Channel { age_restricted: r, age_gate_confirmed: c, ..Default::default() };
    assert!(!is_age_gated(&ch(false, None)));
    assert!(is_age_gated(&ch(true, None)), "restricted with no answer = gated");
    assert!(is_age_gated(&ch(true, Some(false))));
    assert!(!is_age_gated(&ch(true, Some(true))));
}

#[test]
fn errors_are_recognised_by_status_and_code_and_worded_like_desktop() {
    let slow = api(429, Some(SLOWMODE_ERROR_CODE), Some(23));
    assert!(is_slowmode_error(&slow));
    assert_eq!(slowmode_retry_ms(&slow), Some(23_000));
    assert_eq!(failure_reason(&slow).as_deref(), Some("Slowmode: wait 0:23"));
    assert_eq!(failure_reason(&api(429, Some(SLOWMODE_ERROR_CODE), None)).as_deref(), Some("Slowmode is on in this channel"));
    let throttled = api(429, None, Some(3));
    assert!(!is_slowmode_error(&throttled), "the throttler's 429 is not slowmode");
    assert_eq!(failure_reason(&throttled), None);
    let gate = api(403, Some(AGE_GATE_ERROR_CODE), None);
    assert!(is_age_gate_error(&gate) && !is_age_gate_error(&api(403, None, None)));
    assert_eq!(failure_reason(&gate).as_deref(), Some("Confirm you are 18 or older to use this channel"));
    assert_eq!(slowmode_refusal_text(22_400), "Slowmode is on. You can send another message in 0:23.");
}

#[test]
fn settings_failures_are_in_our_words() {
    let m = |e: NetError| settings_error_message(&e);
    let old = NetError::Api { status: 400, message: "property slowmode_seconds should not exist".into(), code: None, retry_after: None };
    assert_eq!(m(old), UNAVAILABLE_MESSAGE);
    assert_eq!(m(api(503, None, None)), UNAVAILABLE_MESSAGE);
    assert_eq!(m(api(403, None, None)), "You don\u{2019}t have permission to manage this channel.");
    assert_eq!(m(NetError::Timeout), "Couldn\u{2019}t reach the server. Check your connection and try again.");
    let raw = NetError::Api { status: 500, message: "QueryFailedError column slowmode_seconds".into(), code: None, retry_after: None };
    assert!(!m(raw).contains("Query"));
}

#[test]
fn the_clock_starts_ticks_expires_and_clamps() {
    let mut k = SlowmodeClock::default();
    assert_eq!(k.left("u", "c", 1_000), 0);
    k.start("u", "c", 30_000, 1_000);
    assert_eq!(k.left("u", "c", 1_000), 30_000);
    assert_eq!(k.left("u", "c", 11_000), 20_000);
    assert_eq!(k.left("u", "other", 11_000), 0, "per channel");
    assert_eq!(k.left("v", "c", 11_000), 0, "per member");
    // an admin lowers 30 s to 5 s: the window shrinks at once; raising it never lengthens a running one
    k.clamp("u", "c", 5_000, 11_000);
    assert_eq!(k.left("u", "c", 11_000), 5_000);
    k.clamp("u", "c", 60_000, 11_000);
    assert_eq!(k.left("u", "c", 11_000), 5_000);
    // switched off
    k.clamp("u", "c", 0, 11_000);
    assert_eq!(k.left("u", "c", 11_000), 0);
    // expiry drops the window
    k.start("u", "c", 1_000, 0);
    assert_eq!(k.left("u", "c", 1_000), 0);
    assert_eq!(k.left("u", "c", 1_001), 0);
    // a zero-length start is ignored
    k.start("u", "c", 0, 0);
    assert_eq!(k.left("u", "c", 0), 0);
}

// ── the engine against a fake of the routes ─────────────────────────────────────────

const SID: &str = "5e5e5e5e-0000-4000-8000-000000000001";
const GEN: &str = "c0000000-0000-4000-8000-000000000001";
const NSFW: &str = "c0000000-0000-4000-8000-000000000002";
const SLOW: &str = "c0000000-0000-4000-8000-000000000003";

#[derive(Default)]
struct Fake {
    /// A server that predates the feature: no fields on the list, whitelist-validated PATCH, no age-gate route.
    old: bool,
    acknowledged: bool,
    slowmode: u64,
    age_restricted: bool,
    log: Vec<(String, String, String)>,
}

/// One list row the way `ChannelsService.listChannels` (origin/main) serialises it.
fn chan(f: &Fake, id: &str, name: &str, slowmode: u64, restricted: bool) -> Value {
    let mut v = json!({ "channel_id": id, "server_id": SID, "kind": "text", "name": name, "position": 0, "topic": null,
        "icon_emoji": null, "icon_name": null, "parent_category_id": null, "my_permissions": (bits::VIEW_CHANNEL | bits::SEND_MESSAGES | bits::READ_MESSAGE_HISTORY).to_string(),
        "latest_epoch": 1, "view_scope": "all" });
    if !f.old {
        v["slowmode_seconds"] = slowmode.into();
        v["age_restricted"] = restricted.into();
        if restricted { v["age_gate_confirmed"] = f.acknowledged.into(); }
    }
    v
}

fn route(f: &Arc<Mutex<Fake>>, m: &str, p: &str, body: &str) -> (u16, Value) {
    let mut f = f.lock().unwrap();
    f.log.push((m.into(), p.into(), body.into()));
    let path = p.split('?').next().unwrap_or("");
    let gate = || (403, json!({ "statusCode": 403, "code": AGE_GATE_ERROR_CODE, "message": "This channel is age-restricted. Confirm you are 18 or older to continue." }));
    match (m, path) {
        ("GET", x) if x == format!("/v1/servers/{SID}/channels") => {
            let list = json!([chan(&f, GEN, "general", 0, false), chan(&f, NSFW, "after-dark", 0, f.age_restricted), chan(&f, SLOW, "slow", f.slowmode, false)]);
            (200, list)
        }
        ("GET", x) if x.starts_with(&format!("/v1/servers/{SID}/")) => (200, json!([])),
        ("GET", x) if x == format!("/v1/channels/{NSFW}/messages") => {
            if f.age_restricted && !f.acknowledged && !f.old { gate() } else { (200, json!([])) }
        }
        ("GET", x) if x.starts_with("/v1/channels/") => (200, json!([])),
        ("POST", "/v1/age-gate/acknowledge") => {
            if f.old { return (404, json!({ "statusCode": 404, "message": "Cannot POST /v1/age-gate/acknowledge" })); }
            f.acknowledged = true;
            (200, json!({ "ok": true, "acknowledged": true }))
        }
        ("PATCH", x) if x.starts_with(&format!("/v1/servers/{SID}/channels/")) => {
            let b: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            if f.old && (b.get("slowmode_seconds").is_some() || b.get("age_restricted").is_some()) {
                return (400, json!({ "statusCode": 400, "message": ["property slowmode_seconds should not exist"], "error": "Bad Request" }));
            }
            if let Some(s) = b.get("slowmode_seconds").and_then(Value::as_u64) { f.slowmode = s; }
            if let Some(a) = b.get("age_restricted").and_then(Value::as_bool) { f.age_restricted = a; }
            (200, json!({ "channel_id": SLOW }))
        }
        ("GET", "/v1/slow429") => (429, json!({ "statusCode": 429, "code": SLOWMODE_ERROR_CODE,
            "message": "Slowmode is on in this channel. You can send another message in 23s.", "retry_after_ms": 22_400, "slowmode_seconds": 30 })),
        _ => (404, json!({ "statusCode": 404, "message": format!("Cannot {m} {path}") })),
    }
}

async fn serve(f: Arc<Mutex<Fake>>) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let f = f.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 1 << 16];
                let mut n = 0;
                loop {
                    let k = sock.read(&mut buf[n..]).await.unwrap_or(0);
                    n += k;
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let want = head.to_lowercase().split("content-length:").nth(1).and_then(|x| x.split("\r\n").next()).and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(0);
                    if k == 0 || head.find("\r\n\r\n").is_some_and(|h| n >= h + 4 + want) { break; }
                }
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let body = head.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
                let (code, out) = route(&f, &m, &p, &body);
                let out = out.to_string();
                let resp = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

async fn engine_with(f: Fake) -> (Arc<Engine>, Arc<Mutex<Fake>>, tempfile::TempDir) {
    let f = Arc::new(Mutex::new(f));
    let port = serve(f.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let e = Engine::open(crate::engine::EngineConfig {
        db_path: None, db_key: [5; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: Some(dir.path().to_path_buf()),
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
    e.api.set_device_id(Some("dev-1".into()));
    e.cache_put_pub("servers_cache_v1", &vec![crate::servers::Server { server_id: SID.into(), name: "S".into(), ..Default::default() }]).unwrap();
    (e, f, dir)
}

fn requests(f: &Arc<Mutex<Fake>>, needle: &str) -> usize { f.lock().unwrap().log.iter().filter(|(_, p, _)| p.contains(needle)).count() }

#[tokio::test(flavor = "multi_thread")]
async fn the_list_fields_decode_and_the_gate_blocks_reads_until_the_account_confirms() {
    let (e, f, _d) = engine_with(Fake { age_restricted: true, slowmode: 30, ..Default::default() }).await;
    let l = e.refresh_server_layout(SID).await.unwrap();
    let get = |id: &str| l.channels.iter().find(|c| c.channel_id == id).unwrap().clone();
    assert_eq!((get(GEN).slowmode_seconds, get(GEN).age_restricted, get(GEN).age_gate_confirmed), (0, false, None));
    assert_eq!((get(NSFW).age_restricted, get(NSFW).age_gate_confirmed), (true, Some(false)));
    assert_eq!(get(SLOW).slowmode_seconds, 30);
    assert!(e.channel_age_gated(NSFW) && !e.channel_age_gated(GEN));

    // Gated: nothing is requested at all (desktop getChannelRows), no rows.
    assert_eq!(e.sync_channel(SID, NSFW, None).await.unwrap(), 0);
    assert_eq!(requests(&f, &format!("/channels/{NSFW}/messages")), 0, "a gated channel's history is never asked for");
    // A live event for it is dropped before decryption.
    assert_eq!(e.ingest_live_channel_message(SID, &json!({ "channel_id": NSFW, "message_id": "m1", "ciphertext_b64": "x" })).await.unwrap(), 0);

    // Confirm once (account level): every restricted channel opens, and the history read goes out.
    e.confirm_age_gate().await.unwrap();
    assert!(!e.channel_age_gated(NSFW));
    assert_eq!(requests(&f, "/age-gate/acknowledge"), 1);
    e.sync_channel(SID, NSFW, None).await.unwrap();
    assert_eq!(requests(&f, &format!("/channels/{NSFW}/messages")), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_list_is_corrected_by_the_servers_403() {
    let (e, f, _d) = engine_with(Fake { ..Default::default() }).await;
    e.refresh_server_layout(SID).await.unwrap();
    assert!(!e.channel_age_gated(NSFW));
    // An admin marks it 18+ after this list was read: the history read is refused 403 AGE_RESTRICTED_UNCONFIRMED.
    f.lock().unwrap().age_restricted = true;
    assert_eq!(e.sync_channel(SID, NSFW, None).await.unwrap(), 0, "a gate refusal is not an error screen");
    assert!(e.channel_age_gated(NSFW), "the refusal flags the cached channel so the gate shows");
    let before = requests(&f, &format!("/channels/{NSFW}/messages"));
    e.sync_channel(SID, NSFW, None).await.unwrap();
    assert_eq!(requests(&f, &format!("/channels/{NSFW}/messages")), before, "and nothing more is asked for");
}

#[tokio::test(flavor = "multi_thread")]
async fn moderation_settings_round_trip_and_an_old_server_answers_in_our_words() {
    let (e, f, _d) = engine_with(Fake::default()).await;
    e.refresh_server_layout(SID).await.unwrap();
    e.set_channel_moderation(SID, SLOW, Some(120), Some(true)).await.unwrap();
    let patch = f.lock().unwrap().log.iter().rev().find(|(m, _, _)| m == "PATCH").cloned().unwrap();
    let body: Value = serde_json::from_str(&patch.2).unwrap();
    assert_eq!(body, json!({ "slowmode_seconds": 120, "age_restricted": true }));
    // Only a CHANGE is sent (refreshed list: 120 / NSFW flag on the fake's one restricted row).
    assert!(e.set_channel_moderation(SID, SLOW, Some(7), None).await.is_err(), "off the ladder");
    let n = f.lock().unwrap().log.iter().filter(|(m, _, _)| m == "PATCH").count();
    e.set_channel_moderation(SID, SLOW, Some(120), None).await.unwrap();
    assert_eq!(f.lock().unwrap().log.iter().filter(|(m, _, _)| m == "PATCH").count(), n, "unchanged = no request");

    let (e, _f, _d) = engine_with(Fake { old: true, ..Default::default() }).await;
    let l = e.refresh_server_layout(SID).await.unwrap();
    assert!(l.channels.iter().all(|c| c.slowmode_seconds == 0 && !c.age_restricted), "an old list = off");
    let err = e.set_channel_moderation(SID, SLOW, Some(30), None).await.unwrap_err().to_string();
    assert!(err.contains(UNAVAILABLE_MESSAGE), "{err}");
    let err = e.confirm_age_gate().await.unwrap_err().to_string();
    assert!(err.contains(AGE_GATE_SAVE_FAILED) && !err.contains("Cannot POST"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_429_body_wait_reaches_the_error_and_the_clock_and_the_composer_refuses() {
    let (e, _f, _d) = engine_with(Fake { slowmode: 30, ..Default::default() }).await;
    e.refresh_server_layout(SID).await.unwrap();
    let err = e.api.request::<Value>(cl_net::reqwest::Method::GET, "/slow429", None::<&()>, true).await.unwrap_err();
    assert!(is_slowmode_error(&err));
    assert_eq!(slowmode_retry_ms(&err), Some(23_000), "retry_after_ms 22400 rounds up to 23 s");
    assert_eq!(failure_reason(&err).as_deref(), Some("Slowmode: wait 0:23"));
    assert_eq!(e.slowmode_left_ms(SLOW), 0);
    e.note_slowmode_error(SLOW, &err);
    let left = e.slowmode_left_ms(SLOW);
    assert!(left > 20_000 && left <= 23_000, "{left}");
    let refusal = e.slowmode_refusal(SLOW).unwrap().to_string();
    assert!(refusal.contains("Slowmode is on. You can send another message in 0:2"), "{refusal}");
    assert!(e.send_text(SLOW, "hi").is_err(), "a new message is held back inside the window");
    assert!(e.slowmode_refusal(GEN).is_none(), "a channel without slowmode never refuses");
    // Any other failure closes the optimistic window (it was a phantom).
    e.note_slowmode_error(SLOW, &api(500, None, None));
    assert_eq!(e.slowmode_left_ms(SLOW), 0);
}
