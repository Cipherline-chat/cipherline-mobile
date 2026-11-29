//! Stickers: the pure rules with desktop's vectors (`utils/stickers/{wire,recent,tags}.test.ts` behaviour), then the engine against a FAKE
//! of the server built from the controller / service behaviour (`apps/api/src/servers/server-stickers.controller.ts`,
//! `server-emojis.service.ts` `listStickers` / `listStickersForUser`). No production, no staging, no real server.
use super::stickers::*;
use crate::engine::Engine;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SID: &str = "0b8f3c1e-1111-4222-8333-444455556666";
const SID2: &str = "0b8f3c1e-1111-4222-8333-444455556667";
const STK: &str = "aaaaaaaa-1111-4222-8333-444455556661";
const STK2: &str = "aaaaaaaa-1111-4222-8333-444455556662";
const P1: &str = "p_0123456789abcdef0123456789abcdef";

fn row(id: &str, name: &str) -> Value {
    json!({ "sticker_id": id, "server_id": SID, "name": name, "description": "waving hello", "tags": ["hi", "greet"], "attachment_id": format!("att-{id}"),
        "key_b64": "a2V5", "nonce_b64": "bm9uY2U=", "animated": false, "created_by": null, "created_at": "2026-11-22T00:00:00Z" })
}

#[test]
fn a_reference_and_a_personal_sticker_parse_and_everything_else_does_not() {
    let server = json!({ "type": "text", "text": "[Sticker: wave]", "sticker": { "source": "server", "id": STK, "name": "wave", "server_id": SID } });
    let r = ref_of(&server).unwrap();
    assert_eq!((r.source.as_str(), r.server_id.as_deref()), ("server", Some(SID)));
    let personal = json!({ "type": "text", "text": "x", "sticker": { "source": "personal", "id": P1, "name": "wave", "mime": "image/webp", "animated": true } });
    assert_eq!(ref_of(&personal).unwrap().animated, Some(true));
    // Only a text message; a well-formed id and name; a known source.
    assert!(ref_of(&json!({ "type": "attachment", "sticker": server["sticker"] })).is_none());
    assert!(ref_of(&json!({ "type": "text", "sticker": { "source": "server", "id": "nope", "name": "wave", "server_id": SID } })).is_none());
    assert!(ref_of(&json!({ "type": "text", "sticker": { "source": "personal", "id": P1, "name": "Bad Name" } })).is_none());
    assert!(ref_of(&json!({ "type": "text", "sticker": { "source": "other", "id": P1, "name": "wave" } })).is_none());
    assert!(ref_of(&json!({ "type": "text", "sticker": "wave" })).is_none());
    assert!(ref_of_json("{\"type\":\"text\",\"text\":\"hi\"}").is_none(), "cheap pre-check");
    assert_eq!(preview_text(&server.to_string()).as_deref(), Some("Sticker: wave"));
}

#[test]
fn build_content_is_desktops_shape() {
    let r = StickerRef { source: "personal".into(), id: P1.into(), name: "wave".into(), server_id: None, mime: Some("image/gif".into()), animated: Some(true) };
    let c = build_content(&r, Some("m1"));
    assert_eq!(c, json!({ "type": "text", "text": "[Sticker: wave]", "reply_to_id": "m1", "sticker": { "source": "personal", "id": P1, "name": "wave", "mime": "image/gif", "animated": true } }));
    let s = StickerRef { source: "server".into(), id: STK.into(), name: "wave".into(), server_id: Some(SID.into()), mime: None, animated: None };
    assert_eq!(build_content(&s, None)["sticker"], json!({ "source": "server", "id": STK, "name": "wave", "server_id": SID }));
}

#[test]
fn payload_problems_follow_the_contract() {
    let ok = |s: Value| payload_problem(&s);
    assert!(ok(json!({ "source": "server", "id": STK, "name": "wave", "server_id": SID })).is_none());
    assert!(ok(json!({ "source": "server", "id": STK, "name": "wave", "server_id": SID, "bytes_b64": "AAAA" })).is_some());
    assert!(ok(json!({ "source": "personal", "id": P1, "name": "wave", "mime": "image/png", "bytes_b64": "AAAA" })).is_none());
    assert!(ok(json!({ "source": "personal", "id": P1, "name": "wave", "mime": "image/svg+xml", "bytes_b64": "AAAA" })).is_some());
    assert!(ok(json!({ "source": "personal", "id": P1, "name": "wave", "mime": "image/png" })).is_some(), "bytes are required");
    assert!(ok(json!({ "source": "personal", "id": P1, "name": "wave", "mime": "image/png", "bytes_b64": "AAAA", "server_id": SID })).is_some());
    assert!(ok(json!({ "source": "personal", "id": P1, "name": "wave", "mime": "image/png", "bytes_b64": "A".repeat(700_000) })).is_some(), "too large");
    assert!(ok(json!("x")).is_some());
}

#[test]
fn search_tags_and_recents() {
    assert!(matches("HI", "wave", Some("waving hi"), &[]));
    assert!(matches(":wav:", "wave", None, &[]), "colons around the query are ignored");
    assert!(matches("greet", "wave", None, &["greet".into()]));
    assert!(!matches("zzz", "wave", Some("hello"), &["a".into()]));
    assert!(matches("  ", "anything", None, &[]));
    let (tags, bad) = parse_tags("Wave, hi hi, bad-tag, a_b");
    assert_eq!((tags, bad), (vec!["wave".to_string(), "hi".into(), "a_b".into()], vec!["bad-tag".to_string()]));
    let rc = |i: u32| Recent { source: "personal".into(), id: format!("p_{i:032x}"), name: "x_y".into(), server_id: None };
    let mut list = vec![];
    for i in 0..20 { list = push_recent(&list, rc(i)); }
    assert_eq!((list.len(), list[0].id.clone()), (RECENT_MAX, rc(19).id));
    let again = push_recent(&list, rc(10));
    assert_eq!((again[0].id.clone(), again.len()), (rc(10).id, RECENT_MAX), "re-sending moves it to the front once");
}

#[test]
fn the_picker_orders_its_sections_like_desktop() {
    let mine = vec![crate::own_sync::stickers::MySticker { id: P1.into(), name: "mine_one".into(), mime: "image/png".into(), animated: false, size: 9, order: 0.0 }];
    let list = |sid: &str, id: &str, name: &str| ServerSticker { sticker_id: id.into(), server_id: sid.into(), name: name.into(), description: Some("hello there".into()), tags: vec!["hi".into()], attachment_id: "a".into(), key_b64: "k".into(), nonce_b64: "n".into(), animated: false };
    let lists = vec![(SID.to_string(), "Alpha".to_string(), vec![list(SID, STK, "wave")]), (SID2.to_string(), "Beta".to_string(), vec![list(SID2, STK2, "party")])];
    let recent = vec![Recent { source: "server".into(), id: STK2.into(), name: "party".into(), server_id: Some(SID2.into()) }, Recent { source: "personal".into(), id: "p_ffffffffffffffffffffffffffffffff".into(), name: "gone".into(), server_id: None }];
    let ids = |q: &str, cur: Option<&str>| sections(q, cur, &recent, &mine, &lists, true).into_iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(ids("", Some(SID)), vec!["recent".to_string(), format!("server:{SID}"), "mine".into(), format!("server:{SID2}")], "recent keeps only what still exists");
    assert_eq!(ids("", None), vec!["recent".to_string(), "mine".into(), format!("server:{SID}"), format!("server:{SID2}")]);
    assert_eq!(ids("hello", None), vec![format!("server:{SID}"), format!("server:{SID2}")], "search by description drops Recent and an empty My stickers");
    assert_eq!(ids("mine", None), vec!["mine".to_string()]);
    assert!(ids("zzzz", None).is_empty());
    // A loaded server with no stickers says so (only when not searching).
    let empty = sections("", Some(SID), &[], &[], &[(SID.into(), "Alpha".into(), vec![])], true);
    assert!(empty[0].empty.as_deref().unwrap().contains("No stickers on this server yet"));
    assert!(sections("", Some(SID), &[], &[], &[], false).iter().all(|s| s.id == "mine"), "nothing yet: no empty line flashes while loading");
}

#[test]
fn the_list_parser_drops_what_a_member_could_not_use() {
    let v = json!([row(STK, "wave"), row(STK, "dup"), row("../x", "evil"), row(STK2, "Bad Name"),
        { "sticker_id": STK2, "name": "no_key", "attachment_id": "a" }, row("aaaaaaaa-1111-4222-8333-444455556663", "party")]);
    let l = parse_list(&v, SID);
    assert_eq!(l.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["wave", "party"]);
    assert_eq!((l[0].description.as_deref(), l[0].tags.clone()), (Some("waving hello"), vec!["hi".to_string(), "greet".into()]));
    assert!(parse_list(&json!({"a": 1}), SID).is_empty());
}

// ── the fake server ──────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Fake {
    /// The routes do not exist (an API that predates stickers: the framework's own 404).
    absent: bool,
    requests: Vec<String>,
    lists: Vec<(String, Vec<Value>)>,
    /// Answer this status to every sticker route (a rollout blip).
    blip: Option<u16>,
    /// attachment id -> the ciphertext the signed URL serves.
    blobs: std::collections::HashMap<String, Vec<u8>>,
}

async fn serve(f: Arc<std::sync::Mutex<Fake>>) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let f = f.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let mut n = 0;
                loop {
                    let k = sock.read(&mut buf[n..]).await.unwrap_or(0);
                    n += k;
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    if k == 0 || head.find("\r\n\r\n").is_some_and(|h| { let cl = head.to_lowercase().split("content-length:").nth(1).and_then(|x| x.split("\r\n").next()).and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(0); n >= h + 4 + cl }) { break; }
                }
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let body = head.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
                let (code, out): (u16, Vec<u8>) = {
                    let mut f = f.lock().unwrap();
                    f.requests.push(format!("{m} {p}"));
                    if let Some(att) = p.strip_prefix("/blob/") {
                        match f.blobs.get(att) { Some(b) => (200, b.clone()), None => (404, b"no".to_vec()) }
                    } else if f.absent { (404, json!({ "message": format!("Cannot {m} {p}"), "error": "Not Found", "statusCode": 404 }).to_string().into_bytes()) }
                    else if let Some(b) = f.blip { (b, json!({ "statusCode": b, "message": "QueryFailedError: relation \"server_emojis\" column kind does not exist" }).to_string().into_bytes()) }
                    else if p == "/v1/attachments/emoji-downloads" {
                        let ids: Vec<String> = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["attachment_ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())).unwrap_or_default();
                        let urls: Vec<Value> = ids.iter().filter(|i| f.blobs.contains_key(*i)).map(|i| json!({ "attachment_id": i, "download_url": format!("http://127.0.0.1:{port}/blob/{i}") })).collect();
                        (200, json!({ "urls": urls }).to_string().into_bytes())
                    } else if p == "/v1/stickers" {
                        (200, json!({ "servers": f.lists.iter().map(|(sid, l)| json!({ "server_id": sid, "stickers": l })).collect::<Vec<_>>() }).to_string().into_bytes())
                    } else if let Some(sid) = p.strip_prefix("/v1/servers/").and_then(|r| r.strip_suffix("/stickers")) {
                        match f.lists.iter().find(|(s, _)| s == sid) {
                            Some((_, l)) => (200, Value::Array(l.clone()).to_string().into_bytes()),
                            None => (403, json!({ "statusCode": 403, "message": "You are not a member of this server" }).to_string().into_bytes()),
                        }
                    } else { (404, json!({ "message": "Sticker not found", "statusCode": 404 }).to_string().into_bytes()) }
                };
                let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len()).as_bytes()).await;
                let _ = sock.write_all(&out).await;
            });
        }
    });
    port
}

async fn engine_with(f: Fake) -> (Arc<Engine>, Arc<std::sync::Mutex<Fake>>) {
    let f = Arc::new(std::sync::Mutex::new(f));
    let port = serve(f.clone()).await;
    (crate::key_pacing::tests::engine_on(port), f)
}

fn asked(f: &Arc<std::sync::Mutex<Fake>>) -> usize { f.lock().unwrap().requests.len() }

#[tokio::test(flavor = "multi_thread")]
async fn lists_load_cache_and_follow_the_server() {
    let (e, f) = engine_with(Fake { lists: vec![(SID.into(), vec![row(STK, "wave"), row(STK2, "party")]), (SID2.into(), vec![])], ..Default::default() }).await;
    assert!(e.server_stickers(SID).is_none(), "never loaded");
    assert_eq!(e.server_sticker_state(SID, STK), "loading");
    let l = e.refresh_server_stickers(SID).await.unwrap();
    assert_eq!(l.len(), 2);
    assert_eq!(e.server_sticker_state(SID, STK), "resolved");
    assert_eq!(e.server_sticker_state(SID, "aaaaaaaa-1111-4222-8333-44445555ffff"), "unavailable", "deleted");
    // Not a member (403): an empty list, quietly, and cached so the message row stops asking.
    assert!(e.refresh_server_stickers(SID2).await.unwrap().is_empty());
    assert_eq!(e.refresh_server_stickers("0b8f3c1e-1111-4222-8333-44445555aaaa").await.unwrap().len(), 0);
    assert!(e.stickers_available());
    // The cross-server read replaces lists, and a server that came back without stickers has none now.
    f.lock().unwrap().lists = vec![(SID.into(), vec![row(STK, "wave")])];
    e.refresh_all_stickers().await.unwrap();
    assert_eq!(e.server_stickers(SID).unwrap().len(), 1);
    assert!(!f.lock().unwrap().requests.iter().any(|r| r.contains("Cannot")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_sticker_routes_is_quiet_and_asked_once() {
    let (e, f) = engine_with(Fake { absent: true, ..Default::default() }).await;
    // Every entry point resolves quietly (no raw "Cannot GET /v1/stickers" anywhere), and after the first 404 nothing is asked again.
    assert!(e.refresh_all_stickers().await.is_ok());
    let first = asked(&f);
    assert_eq!(first, 1);
    assert!(!e.stickers_available());
    for _ in 0..5 {
        assert!(e.refresh_all_stickers().await.is_ok());
        assert!(e.refresh_server_stickers(SID).await.unwrap().is_empty());
    }
    assert_eq!(asked(&f), first, "no request loop: five more rounds cost nothing");
    // The list resolves to "nothing here" (a labelled placeholder), not "loading" forever.
    assert_eq!(e.server_sticker_state(SID, STK), "unavailable");
    // Managing words are ours, never the server's.
    let err = e.sticker_delete(SID, STK).await.unwrap_err().to_string();
    assert_eq!(err, UNAVAILABLE_MESSAGE);
    let up = e.sticker_update(SID, STK, Some("wave"), None, None).await.unwrap_err().to_string();
    assert_eq!(up, UNAVAILABLE_MESSAGE);
    assert!(!err.contains("Cannot") && !err.contains("HTTP"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rollout_blip_is_an_error_with_our_words_and_is_not_remembered() {
    let (e, f) = engine_with(Fake { blip: Some(500), ..Default::default() }).await;
    let err = e.refresh_all_stickers().await.unwrap_err().to_string();
    assert_eq!(err, "Couldn't load server stickers.", "never SQL / framework text");
    assert!(e.stickers_available(), "a 5xx is not remembered as 'no such route'");
    f.lock().unwrap().blip = None;
    f.lock().unwrap().lists = vec![(SID.into(), vec![row(STK, "wave")])];
    assert!(e.refresh_all_stickers().await.is_ok());
    assert_eq!(e.server_stickers(SID).unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn sending_validates_before_it_touches_the_network() {
    let (e, f) = engine_with(Fake::default()).await;
    assert!(e.send_sticker("c", "server", "nope", Some(SID), "wave", None).await.is_err());
    assert!(e.send_sticker("c", "personal", P1, None, "wave", None).await.unwrap_err().to_string().contains("not on this device"));
    assert!(e.send_sticker("c", "unknown", P1, None, "wave", None).await.is_err());
    assert_eq!(asked(&f), 0);
}

#[test]
fn previews_say_what_it_is_not_the_fallback_text() {
    let c = json!({ "type": "text", "text": "[Sticker: wave]", "sticker": { "source": "server", "id": STK, "name": "wave", "server_id": SID } }).to_string();
    // A notification banner (and a reaction banner to it) and a reply quote read "Sticker: wave"; a plain text row is untouched.
    assert_eq!(crate::notif_preview::notif_preview("text", Some("[Sticker: wave]"), &c).text, "Sticker: wave");
    assert_eq!(crate::notif_preview::notif_preview("text", Some("hi"), "{\"type\":\"text\",\"text\":\"hi\"}").text, "hi");
    let m = cl_store::repo::Message {
        id: "m".into(), conversation_id: "c".into(), author_user_id: Some("u".into()), author_device_id: None, kind: "text".into(), content_json: c,
        body_text: Some("[Sticker: wave]".into()), sent_at: "t".into(), order_at: "t".into(), status: "received".into(), edited_at: None, deleted: false,
        placeholder: false, saved: false, reply_to_id: None,
    };
    assert_eq!(crate::reply::snippet_of(&m), "Sticker: wave");
    // A forged sticker field (bad id) is just its text.
    let forged = cl_store::repo::Message { content_json: json!({ "type": "text", "text": "[Sticker: x]", "sticker": { "source": "server", "id": "nope", "name": "wave", "server_id": SID } }).to_string(), body_text: Some("[Sticker: x]".into()), ..m };
    assert_eq!(crate::reply::snippet_of(&forged), "[Sticker: x]");
}

/// An engine on the fake with a real storage directory (the received cache and My stickers are sealed files).
async fn engine_with_storage(f: Fake) -> (Arc<Engine>, Arc<std::sync::Mutex<Fake>>) {
    let f = Arc::new(std::sync::Mutex::new(f));
    let port = serve(f.clone()).await;
    let dir = std::env::temp_dir().join(format!("cl-stickers-test-{}-{port}", std::process::id()));
    let e = Engine::open(crate::engine::EngineConfig {
        db_path: None, db_key: [4; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: Some(dir),
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
    e.api.set_device_id(Some("dev-1".into()));
    (e, f)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_sticker_downloads_decrypts_and_travels_as_bytes_outside_its_server() {
    use cl_crypto::{blob, encoding::b64};
    let png: Vec<u8> = [vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], b"a-server-sticker-picture".to_vec()].concat();
    let key = blob::generate_file_key();
    let iv = blob::generate_iv();
    let ct = blob::seal(key.as_ref(), &iv, &png).unwrap();
    let mut r = row(STK, "wave");
    r["key_b64"] = b64(key.as_ref()).into();
    r["nonce_b64"] = b64(&iv).into();
    let (e, f) = engine_with_storage(Fake { lists: vec![(SID.into(), vec![r])], blobs: [(format!("att-{STK}"), ct)].into(), ..Default::default() }).await;
    e.refresh_server_stickers(SID).await.unwrap();
    // The picture is fetched through the batch route, decrypted with the ROW's key, and cached as ciphertext.
    let (bytes, mime) = e.server_sticker_image(SID, STK, true).await.expect("downloads and decrypts");
    assert_eq!((bytes, mime.as_str()), (png.clone(), "image/png"));
    assert!(f.lock().unwrap().requests.iter().any(|r| r.contains("emoji-downloads")), "through the batch route");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await; // the list refresh also warms the first images in the background
    let before = asked(&f);
    assert_eq!(e.server_sticker_image(SID, STK, false).await.unwrap().0, png, "second read is from the disk cache");
    assert!(asked(&f) == before);
    // Sent into a DM (not its own server): the bytes go inside the message as a PERSONAL sticker (content hash), never a server reference.
    let id = e.send_sticker("dm-1", "server", STK, Some(SID), "wave", None).await.unwrap();
    let row = e.with_store(|s| cl_store::repo::message(s.conn(), &id)).unwrap().unwrap();
    let sent: Value = serde_json::from_str(&row.content_json).unwrap();
    assert_eq!(sent["sticker"]["source"], "personal");
    assert_eq!(sent["sticker"]["id"], crate::own_sync::emojis::id_from_bytes(&png));
    assert!(sent["sticker"].get("server_id").is_none() && sent["sticker"].get("bytes_b64").is_none());
    let wire: Value = serde_json::from_str(&e.attach_stickers(&row.content_json)).unwrap();
    assert_eq!(from_b64_str(wire["sticker"]["bytes_b64"].as_str().unwrap()), png, "the picture rides inside the encrypted message");
    // "Add to My stickers" of a server sticker.
    let (saved, msg) = e.save_to_my_stickers("server", STK, Some(SID), "wave").await;
    assert!(saved, "{msg}");
    assert_eq!(e.my_stickers().len(), 1);
    // PERMANENT (art_retention.rs): a sticker the server's list no longer names (deleted) is still resolved by id on a phone that has seen it:
    // the archive keeps its row and the sealed image stays on disk. Only an id this phone never saw is "unavailable".
    f.lock().unwrap().lists = vec![(SID.into(), vec![])];
    e.refresh_server_stickers(SID).await.unwrap();
    assert_eq!(e.server_sticker_state(SID, STK), "resolved", "removed from the live list, still archived");
    assert_eq!(e.server_sticker_image(SID, STK, false).await.unwrap().0, png, "the cached image survives the list change");
    assert_eq!(e.server_sticker_image_any(STK, false).await.unwrap().0, png, "and resolves with no server context");
    assert_eq!(e.server_sticker_state(SID, "aaaaaaaa-1111-4222-8333-44445555ffff"), "unavailable", "never seen");
    assert!(e.send_sticker("dm-1", "server", STK, Some(SID), "wave", None).await.is_ok());
}

fn from_b64_str(s: &str) -> Vec<u8> { cl_crypto::encoding::from_b64(s).unwrap() }

/// ios-nse: the Notification Service Extension ingests a message while the app is suspended, in a DIFFERENT media directory (the App Group
/// cache). The received sticker's database row is shared, its sealed file is not: the app read "no file" and drew the dashed
/// "not available" box. The app now also looks in the shared directory it was told about (`set_still_dir`) and adopts the file.
#[tokio::test(flavor = "multi_thread")]
async fn a_sticker_the_extension_filed_in_the_shared_cache_still_renders_in_the_app() {
    let png: Vec<u8> = [vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], b"a-sticker-received-by-the-nse".to_vec()].concat();
    let (e, _f) = engine_with_storage(Fake::default()).await;
    let v = crate::personal_emoji::Validated { id: crate::own_sync::emojis::id_from_bytes(&png), name: "wave".into(), mime: "image/png", animated: false, bytes: png.clone() };
    e.store_received_emoji(&v).unwrap();
    assert_eq!(e.personal_sticker_image(&v.id).unwrap().0, png);
    // Move the sealed file to "the extension's" directory: only the row stays in the app's own one.
    let app = e.cfg.media_dir.clone().unwrap();
    let nse = app.with_file_name(format!("{}-nse", app.file_name().unwrap().to_string_lossy()));
    let rel = std::path::Path::new("own").join("recv_emojis").join(format!("{}.enc", v.id));
    std::fs::create_dir_all(nse.join("own").join("recv_emojis")).unwrap();
    std::fs::rename(app.join(&rel), nse.join(&rel)).unwrap();
    assert!(e.personal_sticker_image(&v.id).is_none(), "positive control: without the shared directory the file is missing");
    e.set_still_dir(Some(nse.clone()));
    assert_eq!(e.personal_sticker_image(&v.id).expect("found in the shared cache").0, png);
    assert!(app.join(&rel).is_file(), "adopted into the app's own directory");
    e.set_still_dir(None);
    assert_eq!(e.personal_sticker_image(&v.id).unwrap().0, png, "and still there once the shared directory is not consulted");
}
