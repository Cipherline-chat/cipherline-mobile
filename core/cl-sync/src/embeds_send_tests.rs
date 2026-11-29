//! Sending link previews end to end against a faked API (no site is ever contacted: built previews are put in the session
//! cache directly, exactly where `prepare` would leave them). The fetcher itself is tested in `cl-unfurl`.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cl_store::repo;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use webp_animation::{Encoder, EncoderOptions, EncodingConfig, EncodingType, LossyEncodingConfig};

use crate::embeds_send::*;
use crate::engine::Engine;

const CONV: &str = "55555555-5555-4555-8555-555555555555";
const A: &str = "https://news.example/article";
const B: &str = "https://other.example/post";

/// Embeds are process-global state (the build gate, the preview cache): one test at a time.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|p| p.into_inner())
}

fn engine() -> Arc<Engine> {
    let e = Engine::open(crate::engine::EngineConfig {
        db_path: None, db_key: [7; 32],
        api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: None,
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
    e.api.set_device_id(Some("dev-1".into()));
    e
}

/// A real WebP of roughly `target` bytes (noise does not compress).
fn webp(w: u32, h: u32, noisy: bool) -> Vec<u8> {
    let mut x: u32 = 12345;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..w * h {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        let v = if noisy { (x >> 24) as u8 } else { 90 };
        px.extend_from_slice(&[v, v.wrapping_add(40), 200u8.wrapping_sub(v), 255]);
    }
    let opts = EncoderOptions { encoding_config: Some(EncodingConfig { encoding_type: EncodingType::Lossy(LossyEncodingConfig::default()), quality: 80.0, method: 0 }), ..Default::default() };
    let mut enc = Encoder::new_with_options((w, h), opts).unwrap();
    enc.add_frame(&px, 0).unwrap();
    enc.finalize(0).unwrap().to_vec()
}

fn prepared(url: &str, title: &str, thumb: Option<Vec<u8>>) -> Prepared {
    let enc = thumb.map(|bytes| cl_unfurl::thumb::Encoded { bytes, mime: "image/webp", width: 64, height: 48, flat: false, designed: false });
    Prepared { url: url.into(), embed: json!({ "url": url, "kind": "card", "site": "Example", "title": title }), thumb: enc, icon: None, images: vec![], snapshot_pending: false, ..Default::default() }
}

fn stored(e: &Engine, id: &str) -> Value { serde_json::from_str(&e.with_store(|s| repo::message(s.conn(), id)).unwrap().unwrap().content_json).unwrap() }

/// A fake API that records POST /attachments/initiate bodies and PUT bodies (with their headers), and answers like the real one.
struct Api { port: u16, initiates: Arc<Mutex<Vec<Value>>>, puts: Arc<Mutex<Vec<(String, Vec<u8>)>>> }

async fn fake_api() -> Api {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (initiates, puts) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (i2, p2) = (initiates.clone(), puts.clone());
    let n = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let (i2, p2, n) = (i2.clone(), p2.clone(), n.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                let (head, mut body) = loop {
                    let k = s.read(&mut chunk).await.unwrap_or(0);
                    if k == 0 { return; }
                    buf.extend_from_slice(&chunk[..k]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break (String::from_utf8_lossy(&buf[..p]).into_owned(), buf[p + 4..].to_vec()); }
                };
                let want: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                while body.len() < want { let k = s.read(&mut chunk).await.unwrap_or(0); if k == 0 { break; } body.extend_from_slice(&chunk[..k]); }
                let line = head.lines().next().unwrap_or("").to_owned();
                let reply = if line.starts_with("POST /v1/attachments/initiate") {
                    i2.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or(Value::Null));
                    let id = format!("aaaaaaaa-aaaa-4aaa-8aaa-{:012}", n.fetch_add(1, Ordering::SeqCst));
                    json!({ "attachment_id": id, "upload_url": format!("http://127.0.0.1:{port}/put/{id}") }).to_string()
                } else if line.starts_with("PUT /put/") {
                    p2.lock().unwrap().push((head.clone(), body));
                    String::new()
                } else { "{}".into() };
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await;
            });
        }
    });
    Api { port, initiates, puts }
}

fn engine_on(port: u16) -> Arc<Engine> {
    let e = Engine::open(crate::engine::EngineConfig {
        db_path: None, db_key: [7; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: None,
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
    e.api.set_device_id(Some("dev-1".into()));
    e
}

#[test]
fn which_links_get_a_preview_follows_the_readers_rules() {
    let t = |s: &str| previewable_urls(s);
    assert_eq!(t("see https://news.example/a and [a post](https://other.example/b) too"), ["https://news.example/a", "https://other.example/b"]);
    assert!(t("<https://news.example/a> opted out").is_empty(), "a link written <url> asks for no embed");
    assert!(t("||https://news.example/a|| hidden").is_empty(), "never a link inside a spoiler");
    assert!(t("`https://news.example/a` and\n```\nhttps://news.example/b\n```").is_empty(), "never a link in code");
    assert_eq!(t("http://news.example/a"), ["http://news.example/a"], "an http link is never fetched but gets the minimal card");
    assert!(t("https://cipherline.chat/invite/AbC123 https://cipherline.chat/theme#clth1.abcDEF9").is_empty(), "invite and theme links are drawn locally and never visited");
    // Desktop 2026-11-24 (embeds-media-everywhere): a direct image / GIF is previewed too (its real size and type from its bytes, a copy of an
    // expiring link); KLIPY's media files never are (readers follow KLIPY's opt-in).
    assert_eq!(t("https://example.com/cat.png https://i.imgur.com/AbCdE12.jpg"), ["https://example.com/cat.png", "https://i.imgur.com/AbCdE12.jpg"]);
    assert!(t("https://static2.klipy.com/ii/abc/1d/1b/H3If9Bb35lxCdqQAOo.gif").is_empty(), "never a KLIPY media file");
    assert_eq!(t("https://example.com/clip.mp4"), ["https://example.com/clip.mp4"], "a direct VIDEO file gets a preview now: a frame of it is its picture");
    assert_eq!(t("https://www.youtube.com/watch?v=dQw4w9WgXcQ").len(), 1, "YouTube is previewed");
    assert_eq!(t("https://medal.tv/clips/abcd1234").len(), 1, "a clip page is previewed");
    assert_eq!(t("https://a.example/1 https://a.example/1 https://a.example/2").len(), 2, "one per link");
    let many: String = (0..9).map(|i| format!("https://site{i}.example/p ")).collect();
    assert_eq!(t(&many).len(), 5, "at most five");
}

#[tokio::test]
async fn a_finalized_preview_rides_the_next_send_with_its_small_picture_inline() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine();
    let small = webp(32, 24, false);
    assert!(small.len() <= 12 * 1024, "{}", small.len());
    test_put_ready(A, prepared(A, "News title", Some(small.clone())));
    let text = format!("look {A}");
    assert_eq!(e.embeds_finalize(CONV, &text, &[], None).await.0, 1);
    let id = e.send_text(CONV, &text).unwrap();
    let c = stored(&e, &id);
    let embeds = c["embeds"].as_array().expect("the message carries embeds");
    assert_eq!(embeds.len(), 1);
    assert_eq!((embeds[0]["url"].as_str(), embeds[0]["title"].as_str(), embeds[0]["kind"].as_str()), (Some(A), Some("News title"), Some("card")));
    assert_eq!(embeds[0]["thumb"]["inline_b64"].as_str().unwrap(), cl_crypto::encoding::b64(&small));
    assert_eq!(embeds[0]["thumb"]["mime"], "image/webp");
    // What was sent is exactly what the readers accept.
    assert_eq!(crate::link_embeds::embeds_of_content(&c).len(), 1);
    // Used once: the next message to the same chat carries nothing.
    let id2 = e.send_text(CONV, &text).unwrap();
    assert!(stored(&e, &id2).get("embeds").is_none());
    set_build_enabled(false);
}

#[tokio::test]
async fn a_larger_picture_is_uploaded_as_an_octet_stream_attachment_whose_key_only_travels_in_the_message() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let api = fake_api().await;
    let e = engine_on(api.port);
    let big = webp(420, 300, true);
    assert!(big.len() > 12 * 1024 && big.len() <= 150 * 1024, "{}", big.len());
    test_put_ready(A, prepared(A, "Big picture", Some(big.clone())));
    let text = format!("{A} nice");
    assert_eq!(e.embeds_finalize(CONV, &text, &[], None).await.0, 1);
    let id = e.send_text(CONV, &text).unwrap();
    let t = stored(&e, &id)["embeds"][0]["thumb"].clone();
    // The server learned: an opaque blob of about this size in this conversation, no file name, not even that it is an image.
    let inits = api.initiates.lock().unwrap().clone();
    assert_eq!(inits.len(), 1);
    assert_eq!((inits[0]["mime_type"].as_str(), inits[0]["conversation_id"].as_str()), (Some("application/octet-stream"), Some(CONV)));
    assert!(inits[0].get("filename").is_none() && inits[0].get("file_name").is_none() && inits[0].get("name").is_none());
    let puts = api.puts.lock().unwrap().clone();
    assert_eq!(puts.len(), 1);
    assert!(puts[0].0.to_ascii_lowercase().contains("content-type: application/octet-stream"));
    assert_eq!(puts[0].1.len(), big.len() + 16, "AES-256-GCM: plaintext + tag");
    assert!(!puts[0].1.windows(4).any(|w| w == b"RIFF"), "the server never sees the image");
    // The message holds the reference and the key; opening the uploaded bytes with them gives back the picture.
    assert_eq!(t["byte_size"].as_u64(), Some(big.len() as u64));
    assert_eq!(t["attachment_id"].as_str().map(str::len), Some(36));
    let key = cl_crypto::encoding::from_b64(t["file_key_b64"].as_str().unwrap()).unwrap();
    let iv = cl_crypto::encoding::from_b64(t["file_nonce_b64"].as_str().unwrap()).unwrap();
    assert_eq!((key.len(), iv.len()), (32, 12));
    assert_eq!(cl_crypto::blob::decrypt_blob(&key, &iv, &puts[0].1).unwrap().to_vec(), big);
    assert!(t.get("inline_b64").is_none());
    set_build_enabled(false);
}

#[tokio::test]
async fn an_upload_that_fails_sends_the_card_without_its_picture_and_never_fails_the_send() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine(); // its API port refuses connections
    test_put_ready(A, prepared(A, "Still a card", Some(webp(420, 300, true))));
    assert_eq!(e.embeds_finalize(CONV, A, &[], None).await.0, 1);
    let id = e.send_text(CONV, A).unwrap();
    let em = &stored(&e, &id)["embeds"][0];
    assert_eq!(em["title"], "Still a card");
    assert!(em.get("thumb").is_none());
    set_build_enabled(false);
}

#[tokio::test]
async fn dismissed_links_links_that_left_the_text_and_switched_off_previews_send_nothing() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine();
    test_put_ready(A, prepared(A, "A", None));
    test_put_ready(B, prepared(B, "B", None));
    let text = format!("{A} and {B}");
    // The × on A.
    assert_eq!(e.embeds_finalize(CONV, &text, &[A.to_owned()], None).await.0, 1);
    let c = stored(&e, &e.send_text(CONV, &text).unwrap());
    assert_eq!(c["embeds"].as_array().unwrap().iter().map(|x| x["url"].as_str().unwrap()).collect::<Vec<_>>(), [B]);
    // Staged for one text, sent with another: only what still matches its links rides along.
    assert_eq!(e.embeds_finalize(CONV, &text, &[], None).await.0, 2);
    let c = stored(&e, &e.send_text(CONV, "no links any more").unwrap());
    assert!(c.get("embeds").is_none(), "an embed for a link that is not in the text is never sent");
    assert_eq!(e.embeds_finalize(CONV, &text, &[], None).await.0, 2);
    let c = stored(&e, &e.send_text(CONV, &format!("only {B}")).unwrap());
    assert_eq!(c["embeds"].as_array().unwrap().len(), 1);
    // The setting off: nothing is staged, nothing is sent.
    e.set_setting("privacy.generate_link_previews", Some("false")).unwrap();
    assert!(!e.link_previews_enabled());
    assert_eq!(e.embeds_finalize(CONV, &text, &[], None).await.0, 0);
    assert!(stored(&e, &e.send_text(CONV, &text).unwrap()).get("embeds").is_none());
    // The setting on again but the BUILD gate off: still nothing (a setting restored from a backup cannot override the gate).
    e.set_setting("privacy.generate_link_previews", Some("true")).unwrap();
    assert!(e.link_previews_enabled());
    set_build_enabled(false);
    assert!(!e.link_previews_enabled());
    assert_eq!(e.embeds_finalize(CONV, &text, &[], None).await.0, 0);
    assert!(stored(&e, &e.send_text(CONV, &text).unwrap()).get("embeds").is_none());
    assert!(e.embed_chip(A).await.is_none(), "and no chip is built");
}

#[tokio::test]
async fn a_slow_site_is_dropped_at_the_send_deadline_not_waited_for() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine();
    test_put_loading(A); // a build that never finishes
    let t0 = std::time::Instant::now();
    let (got, late) = e.finalize_embeds(CONV, A, &[], Duration::from_millis(200)).await;
    // The slow site is sent as the MINIMAL card (its site) and listed as late: its better preview is attached after the send.
    assert_eq!(got.len(), 1);
    assert_eq!((got[0]["kind"].as_str(), got[0]["site"].as_str(), got[0].get("title")), (Some("card"), Some("news.example"), None));
    assert_eq!(late, [A]);
    assert!(t0.elapsed() < Duration::from_millis(1000), "{:?}", t0.elapsed());
    set_build_enabled(false);
}

const TT: &str = "https://www.tiktok.com/@scout2015/video/6718335390845095173";

/// THE BUG (2026-11-28; owner: "TikToks won't load but if I do it again it works"): a link whose reader draws it from the link alone (TikTok, Twitch,
/// YouTube, clips, direct media) has NO minimal card, and `finalize_embeds` did `continue` on that BEFORE noting the link was still building. So a TikTok
/// still being unfurled at the 1.5 s cut went out with no embed and was never listed late; the unfurl then finished into the cache, and only sending the
/// same link AGAIN found it ready. It is late now, whether or not there is anything to send for it yet.
#[tokio::test]
async fn a_link_with_no_minimal_card_that_is_still_building_at_send_is_late_so_its_preview_is_attached() {
    let _g = serial();
    set_build_enabled(true);
    for url in [TT, "https://vm.tiktok.com/ZMBJuCX77/", "https://www.twitch.tv/shroud", "https://youtu.be/jNQXAC9IVRw", "https://medal.tv/clips/abcd1234", "https://example.com/c.mp4"] {
        reset();
        let e = engine();
        assert!(minimal_prepared(url).is_none(), "{url}: nothing to send for it while it builds");
        test_put_loading(url);
        let (got, late) = e.finalize_embeds(CONV, url, &[], Duration::from_millis(150)).await;
        assert!(got.is_empty(), "{url}: nothing is sent for it now");
        assert_eq!(late, [url], "{url}: but it is late, so the preview is attached when it lands");
    }
    // End to end: sent without it, then the late edit attaches the preview that landed in the cache.
    reset();
    let e = engine();
    let text = format!("look {TT}");
    test_put_loading(TT);
    let (n, late) = e.embeds_finalize(CONV, &text, &[], None).await;
    assert_eq!((n, late.as_slice()), (0, [TT.to_owned()].as_slice()));
    let id = e.send_text(CONV, &text).unwrap();
    assert!(stored(&e, &id).get("embeds").is_none_or(|v| v.as_array().is_none_or(Vec::is_empty)), "went out with no embed");
    e.with_store(|s| repo::set_message_status(s.conn(), &id, "sent", None)).unwrap();
    // the unfurl finishes: a TikTok player with its cover
    let mut p = prepared(TT, "Scramble up ur name", Some(webp(64, 48, false)));
    p.embed = json!({ "url": TT, "kind": "player", "site": "TikTok", "title": "Scramble up ur name", "player": { "provider": "tiktok", "id": "6718335390845095173" } });
    test_put_ready(TT, p);
    assert_eq!(e.embeds_attach_late(CONV, &id, &text, &late).await, "attached");
    let after = stored(&e, &id);
    assert_eq!((after["embeds"][0]["kind"].as_str(), after["embeds"][0]["title"].as_str()), (Some("player"), Some("Scramble up ur name")));
    set_build_enabled(false);
}

#[tokio::test]
async fn a_nothing_that_is_the_answer_is_not_late_and_one_that_is_a_passing_failure_says_so() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine();
    // A link the site has nothing for: not late (nothing is coming), nothing sent.
    test_put_nothing(TT, false);
    let (got, late) = e.finalize_embeds(CONV, TT, &[], Duration::from_millis(150)).await;
    assert!(got.is_empty() && late.is_empty());
    // What asking comes to, by why there is nothing.
    assert!(matches!(prepare_with(TT, Rebuild::Aged).await, Outcome::None));
    test_put_nothing(TT, true);
    assert!(matches!(prepare_with(TT, Rebuild::Aged).await, Outcome::Failed), "a passing failure is reported as one (the chip offers Retry), not hidden as 'no preview'");
    assert!(e.embed_chip(TT).await.is_none(), "the plain chip call still reads nothing as None");
    assert!(matches!(e.embed_chip_outcome(TT, false).await, Outcome::Failed));
    // A degraded ready card is still a preview (it is shown, with its Retry); it is not hidden either.
    reset();
    test_put_ready(TT, Prepared { transient: true, ..prepared(TT, "TikTok video", None) });
    assert!(matches!(prepare_with(TT, Rebuild::Aged).await, Outcome::Ready(p) if p.transient));
    set_build_enabled(false);
}

#[tokio::test]
async fn an_edit_keeps_the_original_preview_unless_it_was_removed_and_a_bare_invite_gets_none() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine();
    test_put_ready(A, prepared(A, "Original", None));
    let text = format!("v1 {A}");
    e.embeds_finalize(CONV, &text, &[], None).await.0;
    let id = e.send_text(CONV, &text).unwrap();
    assert_eq!(stored(&e, &id)["embeds"].as_array().unwrap().len(), 1);
    let control_of = |e: &Engine| -> Option<Value> {
        e.with_store(|s| repo::outbox_due(s.conn(), i64::MAX).unwrap()).into_iter().filter_map(|i| serde_json::from_str::<Value>(&i.content_json).ok()).filter(|c| c["type"] == "edit").next_back()
    };
    // Edit the words, previews off: no `embeds` on the edit, the message keeps its preview (the link is still there).
    e.set_setting("privacy.generate_link_previews", Some("false")).unwrap();
    assert_eq!(e.embeds_finalize(CONV, &format!("v2 {A}"), &[], Some(&id)).await.0, 1, "the original's preview is carried over");
    e.edit_message(&id, &format!("v2 {A}")).unwrap();
    assert!(control_of(&e).unwrap().get("embeds").is_none(), "nothing changed about the previews: every reader keeps the original's");
    assert_eq!(stored(&e, &id)["embeds"].as_array().unwrap().len(), 1);
    // The × on the original's preview removes it: the edit carries an empty list and the message loses the field.
    assert_eq!(e.embeds_finalize(CONV, &format!("v3 {A}"), &[A.to_owned()], Some(&id)).await.0, 0);
    e.edit_message(&id, &format!("v3 {A}")).unwrap();
    assert_eq!(control_of(&e).unwrap()["embeds"], json!([]));
    assert!(stored(&e, &id).get("embeds").is_none());
    // A bare Cipherline invite goes as a typed server_invite and never carries previews.
    test_put_ready("https://cipherline.chat/invite/AbC123", prepared("https://cipherline.chat/invite/AbC123", "x", None));
    assert_eq!(e.embeds_finalize(CONV, "https://cipherline.chat/invite/AbC123", &[], None).await.0, 0);
    set_build_enabled(false);
}

#[test]
fn the_build_gate_is_off_until_an_app_turns_it_on() {
    let _g = serial();
    set_build_enabled(false);
    assert!(!build_enabled());
    set_build_enabled(true);
    assert!(build_enabled());
    set_build_enabled(false);
}

// ── parity with the reader's own reading of a link (`link_providers`) ──────────────────────────────────────────────
//
// The sender decides which provider adapter runs and what player id it writes (`cl_unfurl::links`); the READER derives the
// same id from the visible link and refuses an embed whose id differs (`link_providers`). The two live in different crates (the
// fetcher cannot depend on the engine), so this runs both over one table, hostile links included, exactly as desktop's
// `provider-links.parity.test.ts` does for its two copies.
const LINKS: &[&str] = &[
    "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s", "https://youtu.be/dQw4w9WgXcQ?t=42", "https://www.youtube.com/shorts/dQw4w9WgXcQ", "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
    "https://www.youtube.com/watch?v=dQw4w9WgXcQ#t=7", "http://m.youtube.com/live/dQw4w9WgXcQ", "https://youtube.com/embed/dQw4w9WgXcQ?start=9", "https://www.youtube.com/watch?v=short",
    "https://youtube.com.evil.example/watch?v=dQw4w9WgXcQ", "https://user:pw@www.youtube.com/watch?v=dQw4w9WgXcQ", "https://youtu.be/dQw4w9WgXcQ?t=999999999", "ftp://youtu.be/dQw4w9WgXcQ",
    "https://clips.twitch.tv/DifficultBumblingHornetPeteZaroll-kszkMZEotS107MhR", "https://www.twitch.tv/shroud/clip/AbcDef-123", "https://m.twitch.tv/clip/AbcDef-123", "https://www.twitch.tv/videos/2931745878",
    "https://twitch.tv/Shroud", "https://www.twitch.tv/directory", "https://www.twitch.tv/settings", "https://clips.twitch.tv/embed", "http://www.twitch.tv/shroud", "https://evil.twitch.tv.example/shroud",
    "https://www.twitch.tv/", "https://www.twitch.tv/a/b/c/d", "https://www.twitch.tv:8443/shroud",
    "https://x.com/elonmusk/status/1585341984679469056", "https://twitter.com/jack/status/20/photo/1", "https://mobile.twitter.com/i/web/status/20", "https://fxtwitter.com/jack/status/20", "https://x.com/jack",
    "https://x.com/jack/status/abc", "https://x.com/jack/status/20/likes", "https://x.com.evil.example/jack/status/20",
    "https://www.tiktok.com/@scout2015/video/6718335390845095173", "https://vm.tiktok.com/ZMabcdEF/", "https://www.tiktok.com/t/ZTabc123/", "https://www.tiktok.com/@scout2015", "https://www.tiktok.com/embed/v2/6718335390845095173",
    "https://www.tiktok.com/v/6718335390845095173.html", "https://www.tiktok.com/@x/photo/6718335390845095173",
    "https://www.reddit.com/r/aww/comments/90bu6w/heat_index/", "https://old.reddit.com/comments/90bu6w", "https://redd.it/90bu6w", "https://www.reddit.com/r/aww/s/AbCdEf1234", "https://www.reddit.com/r/aww/",
    "https://www.reddit.com/user/x/", "https://reddit.com.evil.example/r/aww/comments/90bu6w/",
    "https://medal.tv/games/valorant/clips/nYiYMMGqugp5N9XWt", "https://medal.tv/clips/abcd1234", "https://www.medal.tv/en/clip/abcd1234/xyz", "https://streamable.com/moo12", "https://streamable.com/e/moo12", "https://streamable.com/login",
    "https://i.imgur.com/A61SaA1.gifv", "https://imgur.com/A61SaA1", "https://imgur.com/gallery", "https://tenor.com/view/cat-dance-gif-12345678", "https://tenor.com/en-GB/view/cat-dance-gif-12345678",
    "https://giphy.com/gifs/funny-cat-AbCdEf123", "https://giphy.com/embed/AbCdEf123", "https://medal.tv.evil.example/clips/abcd1234", "https://medal.tv:8443/clips/abcd1234", "https://example.com/",
];

#[test]
fn the_senders_reading_of_a_link_equals_the_readers() {
    use cl_unfurl::links as s;
    use crate::link_providers as r;
    let clip_s = |u: &str| s::clip_link_of(u).map(|c| (c.provider.site().to_owned(), c.id, c.page_url, c.direct_url));
    let clip_r = |u: &str| r::clip_link_of(u).map(|c| (r::clip_provider_label(c.provider).to_owned(), c.id, c.page_url, c.direct_url));
    for u in LINKS {
        assert_eq!(s::youtube_ref_of(u).map(|y| (y.id, y.start, y.short)), r::parse_youtube_link(u).map(|y| (y.id, y.start, y.short)), "youtube {u}");
        assert_eq!(s::twitch_ref_of(u).map(|t| s::twitch_player_id(&t)), r::twitch_ref_of(u).map(|t| r::twitch_player_id(&t)), "twitch {u}");
        assert_eq!(s::x_status_ref_of(u).map(|x| (x.id, x.handle)), r::x_status_ref_of(u).map(|x| (x.id, x.handle)), "x {u}");
        assert_eq!(s::tiktok_ref_of(u).map(|x| (x.id, x.handle, x.short)), r::tiktok_ref_of(u).map(|x| (x.id, x.handle, x.short)), "tiktok {u}");
        assert_eq!(s::reddit_ref_of(u).map(|x| (x.id, x.sub, x.share)), r::reddit_ref_of(u).map(|x| (x.id, x.sub, x.share)), "reddit {u}");
        assert_eq!(s::reddit_ref_of(u).and_then(|x| s::reddit_canonical_url(&x)), r::reddit_ref_of(u).and_then(|x| r::reddit_canonical_url(&x)), "reddit canonical {u}");
        assert_eq!(clip_s(u), clip_r(u), "clip {u}");
    }
    // Positive control: the table really exercises every provider (a parity test over a table where nothing parses proves nothing).
    let n = |f: &dyn Fn(&str) -> bool| LINKS.iter().filter(|u| f(u)).count();
    assert!(n(&|u| s::youtube_ref_of(u).is_some()) >= 6 && n(&|u| s::twitch_ref_of(u).is_some()) >= 5 && n(&|u| s::x_status_ref_of(u).is_some()) >= 3);
    assert!(n(&|u| s::tiktok_ref_of(u).is_some()) >= 4 && n(&|u| s::reddit_ref_of(u).is_some()) >= 4 && n(&|u| s::clip_link_of(u).is_some()) >= 8);
    for (p_s, p_r) in [(s::ClipProvider::Medal, "medal"), (s::ClipProvider::Streamable, "streamable"), (s::ClipProvider::Imgur, "imgur"), (s::ClipProvider::Tenor, "tenor"), (s::ClipProvider::Giphy, "giphy")] {
        for h in ["medal.tv", "www.medal.tv", "cdn.medal.tv", "streamable.com", "cdn-cf-east.streamable.com", "i.imgur.com", "imgur.com", "tenor.com", "media.tenor.com", "media1.tenor.com", "c.tenor.com", "media.giphy.com", "media3.giphy.com",
            "evil.example", "medal.tv.evil.example", "streamable.com.evil.example"] {
            assert_eq!(s::page_host_allowed(p_s, h), r::page_host_allowed(p_r, h), "page host {p_r} {h}");
            assert_eq!(s::media_host_allowed(p_s, h), r::media_host_allowed(p_r, h), "media host {p_r} {h}");
        }
    }
}

// ── 2026-11-23: minimal cards, snapshots, late previews ────────────────────────────────────────────────────────────

fn pixels(w: u32, h: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h { for x in 0..w { px.extend_from_slice(&[(x / 6) as u8, (y / 3) as u8, ((x ^ y) / 5) as u8, 255]); } }
    px
}
fn facts(over: impl FnOnce(&mut cl_unfurl::snapshot::PageFacts)) -> cl_unfurl::snapshot::PageFacts {
    let mut f = cl_unfurl::snapshot::PageFacts { final_url: A.into(), title: "A real story".into(), text: "Lorem ".repeat(300), text_length: 1800, media: 3, ..Default::default() };
    over(&mut f);
    f
}
fn pending(url: &str) -> Prepared { Prepared { snapshot_pending: true, ..prepared(url, "A story", None) } }

#[test]
fn which_links_get_the_minimal_card_when_nothing_better_is_ready() {
    for (u, site) in [("https://news.example/a", "news.example"), ("http://plain.example/a?x=1", "plain.example"), ("https://www.shop.example/p", "shop.example")] {
        let p = minimal_prepared(u).unwrap();
        assert_eq!((p.embed["kind"].as_str(), p.embed["site"].as_str(), p.embed.get("title"), p.snapshot_pending), (Some("card"), Some(site), None, false), "{u}");
    }
    for u in ["https://www.youtube.com/watch?v=dQw4w9WgXcQ", "https://medal.tv/clips/abcd1234", "https://example.com/a.png", "https://example.com/c.mp4", "https://www.twitch.tv/shroud", "https://www.tiktok.com/@x/video/6718335390845095173",
        "https://cipherline.chat/invite/AbC123", "ftp://a.example/", "not a url"] {
        assert!(minimal_prepared(u).is_none(), "{u}: the reader draws it better from the link alone");
    }
}

#[tokio::test]
async fn a_snapshot_is_taken_for_a_wanted_card_without_a_picture_one_at_a_time_and_becomes_its_large_picture() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    test_put_ready(A, pending(A));
    test_put_ready(B, prepared(B, "Has its own picture", Some(webp(32, 24, false))));
    assert!(snapshot_next().await.is_none(), "nobody wants it yet");
    set_draft("conv", &[A.to_owned(), B.to_owned()]);
    let t = snapshot_next().await.expect("a wanted card with no picture");
    assert_eq!(t.url, A, "never the card that has a picture (not eligible)");
    assert!(t.proxy_port > 0 && t.facts_script.contains("innerText"));
    assert!(snapshot_next().await.is_none(), "one at a time");
    // The platform answers with the captured pixels and the page facts: judged and re-encoded by the core.
    snapshot_submit(&t.token, Some(facts(|_| {})), 200, false, 1280, 720, false, pixels(1280, 720)).await.unwrap();
    let p = await_final(A, Instant::now() + Duration::from_secs(1)).await.unwrap();
    let thumb = p.thumb.as_ref().expect("the snapshot is the card's picture");
    assert_eq!((thumb.width, thumb.height, thumb.mime), (1200, 675, "image/webp"));
    assert_eq!(p.embed["image_large"], true);
    assert!(!p.snapshot_pending);
    assert!(snapshot_next().await.is_none(), "done: not taken again");
    set_build_enabled(false);
}

#[tokio::test]
async fn a_wall_never_becomes_a_picture_and_the_card_stays_as_it_was() {
    let _g = serial();
    set_build_enabled(true);
    for (case, why) in [(0, "login"), (1, "bot-wall"), (2, "error"), (3, "blank"), (4, "failed")] {
        reset();
        test_put_ready(A, pending(A));
        set_draft("conv", &[A.to_owned()]);
        let t = snapshot_next().await.unwrap();
        let (f, status, login, px): (Option<_>, u32, bool, Vec<u8>) = match case {
            0 => (Some(facts(|f| { f.visible_password = true; f.text_length = 200; })), 200, false, pixels(1280, 720)),
            1 => (Some(facts(|f| f.captcha_frames = 1)), 200, false, pixels(1280, 720)),
            2 => (Some(facts(|_| {})), 404, false, pixels(1280, 720)),
            3 => (None, 200, false, pixels(1280, 720)),
            _ => (Some(facts(|_| {})), 200, false, vec![1u8; 10]),
        };
        let r = snapshot_submit(&t.token, f, status, login, 1280, 720, false, px).await;
        assert_eq!(r, Err(why), "case {case}");
        let p = await_final(A, Instant::now() + Duration::from_secs(1)).await.unwrap();
        assert!(p.thumb.is_none() && p.embed.get("image_large").is_none(), "{why}: the designed no-picture card, never the screenshot");
    }
    // A page that navigated to a sign-in host is a login page whatever its pixels look like.
    reset();
    test_put_ready(A, pending(A));
    set_draft("conv", &[A.to_owned()]);
    let t = snapshot_next().await.unwrap();
    assert_eq!(snapshot_submit(&t.token, Some(facts(|_| {})), 200, true, 1280, 720, false, pixels(1280, 720)).await, Err("login"));
    set_build_enabled(false);
}

#[tokio::test]
async fn a_snapshot_nobody_wants_any_more_is_cancelled_and_never_applied() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    test_put_ready(A, pending(A));
    set_draft("conv", &[A.to_owned()]);
    let t = snapshot_next().await.unwrap();
    assert!(!snapshot_cancelled(&t.token));
    set_draft("conv", &[]); // the link left the draft (deleted, or dropped with the ×)
    assert!(snapshot_cancelled(&t.token));
    assert_eq!(snapshot_submit(&t.token, Some(facts(|_| {})), 200, false, 1280, 720, false, pixels(1280, 720)).await, Err("cancelled"));
    assert!(await_final(A, Instant::now() + Duration::from_secs(1)).await.unwrap().thumb.is_none());
    // ...but a sent message waiting for it keeps it going (the late hold).
    reset();
    test_put_ready(A, pending(A));
    late_holds().lock().unwrap().insert(A.into(), Instant::now() + Duration::from_secs(5));
    assert!(snapshot_next().await.is_some(), "held for a sent message");
    // The release gate: off = no ticket at all.
    reset();
    test_put_ready(A, pending(A));
    set_draft("conv", &[A.to_owned()]);
    set_build_enabled(false);
    assert!(snapshot_next().await.is_none());
}

#[tokio::test]
async fn a_late_preview_is_attached_by_an_embeds_only_edit_that_readers_do_not_mark_edited() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine();
    test_put_loading(A); // the page is still being read at send
    let text = format!("late {A}");
    let (n, late) = e.embeds_finalize(CONV, &text, &[], None).await;
    assert_eq!((n, late.as_slice()), (1, [A.to_owned()].as_slice()), "sent now as the minimal card, the better one is coming");
    let id = e.send_text(CONV, &text).unwrap();
    let sent = stored(&e, &id);
    assert_eq!((sent["embeds"][0]["kind"].as_str(), sent["embeds"][0]["site"].as_str(), sent["embeds"][0].get("title")), (Some("card"), Some("news.example"), None));
    // The message is delivered; then the real preview (with its snapshot as the large picture) arrives.
    e.with_store(|s| repo::set_message_status(s.conn(), &id, "sent", None)).unwrap();
    test_put_ready(A, Prepared { thumb: Some(cl_unfurl::thumb::Encoded { bytes: webp(64, 36, false), mime: "image/webp", width: 1200, height: 675, flat: false, designed: false }), ..prepared(A, "The real title", None) });
    let outcome = e.embeds_attach_late(CONV, &id, &text, &late).await;
    assert_eq!(outcome, "attached");
    let after = stored(&e, &id);
    assert_eq!((after["text"].as_str(), after["embeds"][0]["title"].as_str()), (Some(text.as_str()), Some("The real title")));
    assert!(after["embeds"][0]["thumb"].is_object());
    // The edit on the wire is flagged embeds-only, carries the same text, and is NOT shown as edited here (the reader's own rule).
    let edit = e.with_store(|s| repo::outbox_due(s.conn(), i64::MAX).unwrap()).into_iter().filter_map(|i| serde_json::from_str::<Value>(&i.content_json).ok()).find(|c| c["type"] == "edit").unwrap();
    assert_eq!((edit["embeds_only"].as_bool(), edit["text"].as_str(), edit["target_id"].as_str()), (Some(true), Some(text.as_str()), Some(id.as_str())));
    assert!(e.with_store(|s| repo::message(s.conn(), &id)).unwrap().unwrap().edited_at.is_none(), "an embeds-only edit does not mark the message edited");
    set_build_enabled(false);
}

#[tokio::test]
async fn a_late_preview_is_given_up_when_the_message_was_edited_meanwhile_or_nothing_better_came() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let e = engine();
    test_put_loading(A);
    let text = format!("late {A}");
    let (_, late) = e.embeds_finalize(CONV, &text, &[], None).await;
    let id = e.send_text(CONV, &text).unwrap();
    e.with_store(|s| repo::set_message_status(s.conn(), &id, "sent", None)).unwrap();
    // A real edit of the words wins: the late preview is dropped, the message is not touched.
    e.edit_message(&id, &format!("late {A} (fixed)")).unwrap();
    test_put_ready(A, prepared(A, "The real title", Some(webp(32, 24, false))));
    assert_eq!(e.embeds_attach_late(CONV, &id, &text, &late).await, "changed");
    assert!(stored(&e, &id)["embeds"][0].get("title").is_none());
    // Nothing better than what went out: no edit at all.
    reset();
    test_put_ready(A, prepared(A, "Same", Some(webp(32, 24, false))));
    let (_, late2) = e.embeds_finalize(CONV, &text, &[], None).await;
    assert!(late2.is_empty(), "ready: nothing is late");
    let id2 = e.send_text(CONV, &text).unwrap();
    e.with_store(|s| repo::set_message_status(s.conn(), &id2, "sent", None)).unwrap();
    assert_eq!(e.embeds_attach_late(CONV, &id2, &text, &[A.to_owned()]).await, "nothing-better");
    set_build_enabled(false);
}

#[test]
fn improves_on_matches_desktop() {
    let sent_min = json!({ "url": A, "kind": "card", "site": "news.example" });
    let sent_pic = json!({ "url": A, "kind": "card", "site": "n", "title": "T", "thumb": { "mime": "image/webp", "width": 1, "height": 1, "inline_b64": "AAAAAAAAAAAAAAAAAAAAAAAA" } });
    let with_pic = Prepared { thumb: Some(cl_unfurl::thumb::Encoded { bytes: vec![0; 40], mime: "image/webp", width: 1, height: 1, flat: false, designed: false }), ..prepared(A, "T", None) };
    assert!(improves_on(None, &with_pic), "nothing went out for the link");
    assert!(improves_on(Some(&sent_min), &with_pic), "a picture where there was none");
    assert!(improves_on(Some(&sent_min), &prepared(A, "T", None)), "a real card over the minimal one");
    assert!(!improves_on(Some(&sent_pic), &with_pic), "already had a picture");
    assert!(!improves_on(Some(&sent_min), &minimal_prepared(A).unwrap()), "minimal over minimal");
}


// ── 2026-11-24: always a thumbnail ─────────────────────────────────────────────────────────────────────────────────

const V: &str = "https://example.com/clip.mp4";

fn designed_enc() -> cl_unfurl::thumb::Encoded {
    cl_unfurl::designed::designed_thumb(&cl_unfurl::designed::DesignSpec { label: "example.com", color: None, icon: None, play: true }).unwrap()
}
fn video_embed(url: &str) -> Value { json!({ "url": url, "kind": "video", "site": "example.com", "media": { "url": url, "mime": "video/mp4" } }) }
fn video_pending(url: &str) -> Prepared {
    Prepared {
        url: url.into(), embed: video_embed(url), thumb: Some(designed_enc()), snapshot_pending: true,
        frame: Some(FrameTarget { url: url.into(), hosts: crate::link_embed_media::MediaHosts::Any }), ..Default::default()
    }
}
fn frame_pixels(w: u32, h: u32, detail: bool) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..h { for x in 0..w { let l = if detail { (60 + ((x / 4 + y / 4) % 2) * 120) as u8 } else { 2 }; v.extend_from_slice(&[l, l, l, 255]); } }
    v
}

#[test]
fn a_designed_picture_is_not_a_picture_of_the_page_so_a_real_one_later_improves_on_it() {
    let d = designed_enc();
    assert!(d.designed);
    let designed_only = Prepared { thumb: Some(d.clone()), ..prepared(A, "T", None) };
    assert!(!designed_only.has_picture() && designed_only.designed());
    let sent_designed = json!({ "url": A, "kind": "card", "site": "S", "title": "T", "thumb": { "mime": "image/webp", "width": 640, "height": 360, "inline_b64": "AAAAAAAAAAAAAAAAAAAAAAAA", "designed": true } });
    let real = prepared(A, "T", Some(webp(32, 24, false)));
    assert!(improves_on(Some(&sent_designed), &real), "designed -> real picture is an improvement");
    let sent_real = json!({ "url": A, "kind": "card", "site": "S", "title": "T", "thumb": { "mime": "image/webp", "width": 32, "height": 24, "inline_b64": "AAAAAAAAAAAAAAAAAAAAAAAA" } });
    assert!(!improves_on(Some(&sent_real), &real));
    assert!(!improves_on(Some(&sent_designed), &designed_only), "designed -> designed is nothing");
}

#[tokio::test]
async fn the_designed_flag_rides_the_wire_picture_and_survives_the_readers_validator() {
    let wire = json!({ "url": A, "kind": "card", "site": "S", "thumb": { "mime": "image/webp", "width": 640, "height": 360, "inline_b64": "AAAAAAAAAAAAAAAAAAAAAAAA", "designed": true } });
    let clean = crate::link_embeds::sanitize_link_embed(&wire).unwrap();
    assert_eq!(clean["thumb"]["designed"], true);
    let plain = json!({ "url": A, "kind": "card", "site": "S", "thumb": { "mime": "image/webp", "width": 640, "height": 360, "inline_b64": "AAAAAAAAAAAAAAAAAAAAAAAA", "designed": "yes" } });
    assert!(crate::link_embeds::sanitize_link_embed(&plain).unwrap()["thumb"].get("designed").is_none(), "only the literal true");
}

#[tokio::test]
async fn a_good_frame_becomes_the_picture_and_the_videos_real_size_and_length_go_into_media() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    test_put_ready(V, video_pending(V));
    set_draft("conv", &[V.to_owned()]);
    let tok = test_start_grab(V, 5_000_000);
    assert!(grab_offer(&tok, 1.0, frame_pixels(64, 36, false), 64, 36), "a black first frame: ask for more");
    assert!(!grab_offer(&tok, 6.0, frame_pixels(64, 36, true), 64, 36), "two taken, the best has detail: stop");
    grab_finish(&tok, 1920, 1080, 61.234).await.unwrap();
    let p = await_final(V, Instant::now() + Duration::from_secs(1)).await.unwrap();
    let t = p.thumb.as_ref().unwrap();
    assert!(!t.designed && !t.flat, "the frame replaced the designed picture");
    assert!(p.has_picture() && !p.snapshot_pending && p.frame.is_none());
    assert_eq!((p.embed["media"]["width"].as_u64(), p.embed["media"]["height"].as_u64(), p.embed["media"]["duration_s"].as_f64()), (Some(1920), Some(1080), Some(61.23)));
    assert!(!coming(V), "done");
    assert!(grab_next().await.is_none(), "not grabbed again");
    set_build_enabled(false);
}

#[tokio::test]
async fn an_all_black_video_keeps_the_designed_picture_and_never_sends_a_black_frame() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    test_put_ready(V, video_pending(V));
    set_draft("conv", &[V.to_owned()]);
    let tok = test_start_grab(V, 5_000_000);
    for at in [1.0, 6.0, 15.0] { grab_offer(&tok, at, frame_pixels(64, 36, false), 64, 36); }
    assert_eq!(grab_finish(&tok, 1920, 1080, 60.0).await.err(), Some("flat"));
    let p = await_final(V, Instant::now() + Duration::from_secs(1)).await.unwrap();
    assert!(p.thumb.as_ref().unwrap().designed && p.embed["media"].get("width").is_none());
    assert!(!p.snapshot_pending && p.frame.is_none());
    set_build_enabled(false);
}

#[tokio::test]
async fn a_failed_grab_goes_on_to_a_page_snapshot_only_when_the_unfurler_allowed_one() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    // Allowed: after the failure the link waits for a snapshot (and is no longer served by grab_next).
    test_put_ready(V, Prepared { snapshot_ok: true, ..video_pending(V) });
    set_draft("conv", &[V.to_owned()]);
    let tok = test_start_grab(V, 5_000_000);
    grab_abort(&tok, "failed");
    assert!(coming(V), "a snapshot is still coming");
    assert!(grab_next().await.is_none(), "the frame stage is over");
    let t = snapshot_next().await.expect("the snapshot is next");
    assert_eq!(t.url, V);
    snapshot_abort(&t.token, "test").await;
    // Not allowed: the designed picture is final.
    reset();
    test_put_ready(V, video_pending(V));
    set_draft("conv", &[V.to_owned()]);
    let tok = test_start_grab(V, 5_000_000);
    grab_abort(&tok, "failed");
    assert!(!coming(V));
    assert!(snapshot_next().await.is_none());
    set_build_enabled(false);
}

#[tokio::test]
async fn a_link_with_a_video_is_served_to_the_frame_stage_and_never_to_the_snapshot_first() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    test_put_ready(V, Prepared { snapshot_ok: true, ..video_pending(V) });
    set_draft("conv", &[V.to_owned()]);
    assert!(snapshot_next().await.is_none(), "the frame grab goes first");
    set_build_enabled(false);
}

#[tokio::test]
async fn a_grab_read_is_refused_without_a_token_past_the_budget_the_time_and_after_a_cancel_and_ends_at_the_end_of_the_file() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    assert_eq!(grab_read("nope", 0, 10).await.err(), Some("closed"));
    test_put_ready(V, video_pending(V));
    set_draft("conv", &[V.to_owned()]);
    let tok = test_start_grab(V, 1000);
    assert_eq!(grab_read(&tok, 1000, 10).await.unwrap(), Vec::<u8>::new(), "the end of the file: nothing, no request");
    assert_eq!(grab_read(&tok, 5000, 10).await.unwrap(), Vec::<u8>::new(), "past the end");
    test_grab_charge(&tok, cl_unfurl::frame::GRAB_BYTE_BUDGET);
    assert_eq!(grab_read(&tok, 0, 10).await.err(), Some("budget"), "24 MiB used: no more upstream");
    assert_eq!(test_grab_used(&tok), Some(cl_unfurl::frame::GRAB_BYTE_BUDGET));
    // A link that left every draft cancels its grab: its reads stop.
    set_draft("conv", &[]);
    assert!(grab_cancelled(&tok));
    assert_eq!(grab_read(&tok, 0, 10).await.err(), Some("cancelled"));
    assert!(!grab_offer(&tok, 1.0, frame_pixels(8, 8, true), 8, 8), "no frame is taken for a cancelled grab");
    assert_eq!(grab_finish(&tok, 640, 360, 10.0).await.err(), Some("cancelled"));
    set_build_enabled(false);
}

#[tokio::test]
async fn a_media_url_off_the_providers_hosts_is_never_a_frame_target() {
    // The unfurler's media url is only a candidate: playback's host rules decide (Engine::grab_target).
    assert!(Engine::grab_target("https://medal.tv/clips/abcd1234", "https://cdn.medal.tv/mediac/x.mp4").is_some());
    assert!(Engine::grab_target("https://medal.tv/clips/abcd1234", "https://evil.example/x.mp4").is_none());
    assert!(Engine::grab_target("https://medal.tv/clips/abcd1234", "http://cdn.medal.tv/x.mp4").is_none(), "https only");
    assert!(Engine::grab_target("https://medal.tv/clips/abcd1234", "https://cdn.medal.tv:8443/x.mp4").is_none(), "no port");
    assert!(Engine::grab_target("https://medal.tv/clips/abcd1234", "https://cdn.medal.tv/x.gif").is_none(), "an image path never");
    assert!(Engine::grab_target("https://example.com/clip.mp4", "https://example.com/clip.mp4").is_some());
    assert!(Engine::grab_target("https://example.com/clip.mp4", "https://169.254.169.254/clip.mp4").is_none(), "a direct link's media is the link itself");
    assert!(Engine::grab_target("https://example.com/page", "https://example.com/clip.mp4").is_none(), "an ordinary page has no frame target");
    assert!(Engine::grab_target("https://x.com/u/status/1", "https://video.twimg.com/ext_tw_video/1/pu/vid/1.mp4").is_some());
    assert!(Engine::grab_target("https://x.com/u/status/1", "https://evil.example/1.mp4").is_none());
}

/// Live (network): `cargo test -p cl-sync live_grab -- --ignored --nocapture`. A real public mp4 through grab_next / grab_read.
#[tokio::test]
#[ignore]
async fn live_grab_of_a_public_mp4() {
    let _g = serial();
    set_build_enabled(true);
    reset();
    let u = "https://interactive-examples.mdn.mozilla.net/media/cc0-videos/flower.mp4";
    let p = prepare(u).await.expect("a preview");
    eprintln!("kind={} frame={} designed={} pending={} media={}", p.embed["kind"], p.frame.is_some(), p.designed(), p.snapshot_pending, p.embed["media"]);
    set_draft("conv", &[u.to_owned()]);
    let t = grab_next().await;
    eprintln!("ticket: {:?}", t.as_ref().map(|t| (t.size, t.mime.clone())));
    let t = t.expect("a grab ticket");
    let head = grab_read(&t.token, 0, 4096).await.expect("read");
    eprintln!("read {} bytes, ftyp={:?}", head.len(), &head[4..8.min(head.len())]);
    let tail = grab_read(&t.token, t.size.saturating_sub(1000), 4096).await.expect("tail");
    eprintln!("tail {} bytes; used={:?}", tail.len(), test_grab_used(&t.token));
    grab_abort(&t.token, "test");
    set_build_enabled(false);
}

/// Desktop embeds-media-everywhere (2026-11-24): the sender's copy of an expiring link's media.
#[path = "embeds_copy_tests.rs"]
mod copy_tests;
