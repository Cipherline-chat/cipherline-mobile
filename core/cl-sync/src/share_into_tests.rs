//! share-into, engine side: the app and the iOS Share Extension are two processes on one database (two `Engine`s on one file, like
//! xproc_tests.rs). What the extension queues is held for it: the app's flush must never transmit it too, and gets it back the moment
//! the extension lets go (or its hold runs out).
use std::path::Path;
use std::sync::Arc;

use cl_store::repo;

use crate::engine::{keys as k, Engine, EngineConfig};
use crate::servers::{Channel, Server, ServerLayout};
use crate::share_into::{ShareFile, ShareNeeds, ShareTarget, HOLD_PREFIX};

const SID: &str = "11111111-1111-4111-8111-111111111111";
const CID: &str = "22222222-2222-4222-8222-222222222222";
const RO: &str = "33333333-3333-4333-8333-333333333333";
const SEND_ONLY: &str = "44444444-4444-4444-8444-444444444444";

fn open(path: &Path, lean: bool) -> Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: Some(path.to_path_buf()),
        db_key: [7; 32],
        api: cl_net::ApiConfig {
            base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(),
            platform: "ios".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![],
        },
        device_name: "test".into(),
        media_dir: None,
    }).unwrap();
    e.set_lean(lean);
    e
}

/// VIEW_CHANNEL + EMBED_LINKS, plus SEND_MESSAGES / ATTACH_FILES as asked.
fn perms(send: bool, attach: bool) -> String {
    use crate::server_admin::bits;
    let mut p = bits::VIEW_CHANNEL | bits::EMBED_LINKS;
    if send { p |= bits::SEND_MESSAGES; }
    if attach { p |= bits::ATTACH_FILES; }
    p.to_string()
}

fn pair() -> (tempfile::TempDir, Arc<Engine>, Arc<Engine>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let app = open(&path, false);
    app.with_store(|s| {
        repo::meta_set(s.conn(), k::USER_ID, "me").unwrap();
        repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap();
        repo::meta_set(s.conn(), k::ACCESS, "A1").unwrap();
        repo::meta_set(s.conn(), k::REFRESH, "R1").unwrap();
    });
    let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 60_000);
    app.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
    app.cache_put_pub("servers_cache_v1", &vec![Server { server_id: SID.into(), name: "Book Club".into(), ..Default::default() }]).unwrap();
    let ch = |id: &str, name: &str, p: String| Channel { channel_id: id.into(), server_id: SID.into(), kind: "text".into(), name: name.into(), my_permissions: p, ..Default::default() };
    let voice = Channel { channel_id: "voice".into(), server_id: SID.into(), kind: "voice".into(), name: "Lounge".into(), my_permissions: perms(true, true), ..Default::default() };
    app.cache_put_pub(&format!("server_layout_v1:{SID}"), &ServerLayout {
        categories: vec![],
        channels: vec![ch(CID, "general", perms(true, true)), ch(RO, "rules", perms(false, false)), ch(SEND_ONLY, "links", perms(true, false)), voice],
        ..Default::default()
    }).unwrap();
    let nse = open(&path, true);
    (dir, app, nse)
}

fn target(id: &str, kind: &str) -> ShareTarget {
    ShareTarget { id: id.into(), kind: kind.into(), title: id.into(), server_id: None, server_name: None, other_user_id: None, server_icon: None, activity_ms: 0 }
}

fn file(dir: &Path, name: &str) -> ShareFile {
    let p = dir.join(name);
    // The smallest well-formed JPEG the strict (fail-closed, content-sniffed) stripper accepts: SOI, an empty SOS, two scan bytes, EOI.
    let jpeg: &[u8] = &[0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x02, 0x12, 0x34, 0xFF, 0xD9];
    std::fs::write(&p, jpeg).unwrap();
    ShareFile { path: p.to_string_lossy().into(), name: name.into(), mime: "image/jpeg".into(), size: jpeg.len() as u64 }
}

fn attempts(e: &Engine, id: &str) -> Option<u32> { e.with_read(|s| repo::outbox_item(s.conn(), id)).unwrap().map(|i| i.attempts) }

fn flush(e: &Arc<Engine>) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(10), e.flush_outbox()).await }).expect("flush ends");
}

#[test]
fn channels_offered_follow_the_cached_permissions() {
    let (_d, app, _nse) = pair();
    let servers = app.share_server_inputs();
    assert_eq!(servers.len(), 1);
    let s = &servers[0];
    assert_eq!(s.name, "Book Club");
    let with_files = crate::share_into::build_targets(&[], &servers, ShareNeeds { files: true, link: false }, "");
    let ids: Vec<&str> = with_files.servers[0].channels.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec![CID], "files: SEND + ATTACH only; no read-only, no voice");
    let text_only = crate::share_into::build_targets(&[], &servers, ShareNeeds::default(), "");
    let ids: Vec<&str> = text_only.servers[0].channels.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec![CID, SEND_ONLY], "text: SEND only");
}

#[test]
fn channel_activity_comes_from_its_newest_message() {
    let (_d, app, _nse) = pair();
    let at = cl_crypto::time::to_iso(1_700_000_000_000);
    app.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
        id: "m1".into(), conversation_id: CID.into(), author_user_id: Some("u2".into()), author_device_id: None, kind: "text".into(),
        content_json: "{}".into(), body_text: Some("hi".into()), sent_at: at.clone(), order_at: at, status: "received".into(),
        edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
    })).unwrap();
    let s = app.share_server_inputs();
    assert_eq!(s[0].channels.iter().find(|c| c.id == CID).unwrap().activity_ms, 1_700_000_000_000);
}

#[test]
fn the_extension_holds_what_it_queues_and_the_app_never_sends_it_too() {
    let (d, app, nse) = pair();
    let f = file(d.path(), "photo.jpg");
    let known = vec![target("dm1", "dm"), target(CID, "channel")];
    let staging = d.path().join("outgoing");
    let q = nse.share_queue(&["dm1".into(), CID.into()], &[f.clone()], Some("look at this https://example.com"), &known, &staging, true).unwrap();
    assert_eq!(q.len(), 2);
    for t in &q { assert_eq!(t.error, None, "{t:?}"); assert_eq!(t.message_ids.len(), 2, "one message per file, then the text"); }
    let all: Vec<String> = q.iter().flat_map(|t| t.message_ids.clone()).collect();
    // Every item carries a live hold, written with its outbox row.
    let holds = app.live_holds();
    for id in &all { assert!(holds.contains_key(id), "held {id}"); }
    assert!(!nse.share_holding(), "the queue-time hold is cleared afterwards");
    // Each destination has its OWN copy (the outbox deletes each after its upload); the caller's file is untouched.
    assert!(Path::new(&f.path).exists());
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 2);
    // The app's flush (the API is unreachable: every attempt it makes is a Retry that bumps `attempts`) leaves every held item alone.
    let normal = app.send_reply("dm1", "typed in the app", None).unwrap();
    flush(&app);
    for id in &all { assert_eq!(attempts(&app, id), Some(0), "the app did not touch held {id}"); }
    assert_eq!(attempts(&app, &normal), Some(0), "a later message of the same chat waits behind the held one (no overtaking)");
    // The extension lets go: the app sends it now.
    nse.share_release(&all);
    assert!(app.live_holds().is_empty());
    flush(&app);
    let dm_first = &q.iter().find(|t| t.target_id == "dm1").unwrap().message_ids[0];
    // Released: the app's flush transmitted it (this test engine has no identity keys, so it settles as a failure, not "pending").
    assert_ne!(app.share_status(std::slice::from_ref(dm_first))[0].status, "pending", "the app's flush took it");
}

#[test]
fn an_expired_hold_is_void() {
    let (_d, app, _nse) = pair();
    app.with_store(|s| repo::meta_set(s.conn(), &format!("{HOLD_PREFIX}old"), &(cl_net::api::now_ms() - 1).to_string())).unwrap();
    app.with_store(|s| repo::meta_set(s.conn(), &format!("{HOLD_PREFIX}live"), &(cl_net::api::now_ms() + 60_000).to_string())).unwrap();
    let h = app.live_holds();
    assert!(h.contains_key("live") && !h.contains_key("old"));
}

#[test]
fn the_app_queues_without_a_hold() {
    let (d, app, _nse) = pair();
    let q = app.share_queue(&["dm1".into()], &[file(d.path(), "a.jpg")], None, &[target("dm1", "dm")], &d.path().join("o"), false).unwrap();
    assert_eq!(q[0].message_ids.len(), 1);
    assert!(app.live_holds().is_empty());
}

#[test]
fn destinations_outside_the_offered_list_are_refused_with_the_reason() {
    let (d, app, _nse) = pair();
    let f = file(d.path(), "a.jpg");
    let known = vec![target(CID, "channel")];
    let q = app.share_queue(&[RO.into(), SEND_ONLY.into(), "gone".into(), CID.into()], &[f], None, &known, &d.path().join("o"), false).unwrap();
    let by = |id: &str| q.iter().find(|t| t.target_id == id).unwrap().clone();
    assert!(by(RO).error.unwrap().contains("permission to send"));
    assert!(by(SEND_ONLY).error.unwrap().contains("attach files"));
    assert!(by("gone").error.unwrap().contains("isn't available"));
    assert!(by(RO).message_ids.is_empty());
    assert_eq!(by(CID).error, None);
    assert_eq!(by(CID).message_ids.len(), 1);
}

#[test]
fn a_file_over_the_tier_limit_queues_nothing() {
    let (d, app, _nse) = pair();
    let mut f = file(d.path(), "movie.mov");
    f.size = crate::chat_perms::FREE_UPLOAD_BYTES + 1;
    let e = app.share_queue(&["dm1".into()], &[f], Some("hi"), &[target("dm1", "dm")], &d.path().join("o"), false).unwrap_err().to_string();
    assert!(e.contains("free-tier upload limit"), "{e}");
    assert!(app.with_read(|s| repo::outbox_due(s.conn(), i64::MAX)).unwrap().is_empty());
}

#[test]
fn duplicate_targets_send_once_and_more_than_five_are_refused() {
    let (d, app, _nse) = pair();
    let q = app.share_queue(&["dm1".into(), "dm1".into()], &[], Some("hi"), &[target("dm1", "dm")], &d.path().join("o"), false).unwrap();
    assert_eq!(q.len(), 1);
    let six: Vec<String> = (0..6).map(|i| format!("t{i}")).collect();
    assert!(app.share_queue(&six, &[], Some("hi"), &[], &d.path().join("o"), false).is_err());
}

#[test]
fn status_reads_pending_retrying_and_failed() {
    let (d, app, _nse) = pair();
    let q = app.share_queue(&["dm1".into()], &[], Some("hello"), &[target("dm1", "dm")], &d.path().join("o"), false).unwrap();
    let id = q[0].message_ids[0].clone();
    assert_eq!(app.share_status(&[id.clone()])[0].status, "pending");
    // A transient failure (offline, 429) backs off: still queued.
    app.with_store(|s| repo::outbox_failed(s.conn(), &id, cl_net::api::now_ms())).unwrap();
    assert_eq!(app.share_status(&[id.clone()])[0].status, "retrying");
    // A definite refusal: failed, with the reason the chat shows.
    app.with_store(|s| { repo::outbox_remove(s.conn(), &id).unwrap(); repo::set_message_status(s.conn(), &id, "failed", None) }).unwrap();
    let st = app.share_status(&[id.clone()]);
    assert_eq!(st[0].status, "failed");
    assert!(st[0].reason.is_some());
    assert_eq!(app.share_status(&["no-such".into()])[0].status, "failed");
}

#[test]
fn a_shared_link_is_refused_where_links_are_not_allowed() {
    let (d, app, _nse) = pair();
    // Take EMBED_LINKS away from #general.
    let mut l: ServerLayout = app.server_layout(SID).unwrap();
    l.channels[0].my_permissions = (crate::server_admin::bits::VIEW_CHANNEL | crate::server_admin::bits::SEND_MESSAGES).to_string();
    app.cache_put_pub(&format!("server_layout_v1:{SID}"), &l).unwrap();
    let q = app.share_queue(&[CID.into(), "dm1".into()], &[], Some("https://example.com"), &[target("dm1", "dm")], &d.path().join("o"), false).unwrap();
    assert!(q[0].error.as_deref().unwrap().contains("can't send links"), "{:?}", q[0]);
    assert!(q[0].message_ids.is_empty());
    assert_eq!(q[1].error, None);
}

#[test]
fn the_extension_transmits_its_own_items_even_in_lean_mode_and_hands_back_what_it_cannot_finish() {
    let (d, app, nse) = pair();
    let q = nse.share_queue(&["dm1".into()], &[], Some("from Photos"), &[target("dm1", "dm")], &d.path().join("o"), true).unwrap();
    let ids = q[0].message_ids.clone();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    // No time at all: nothing is attempted, and the item is the app's now.
    let st = rt.block_on(nse.share_transmit(&ids, 0));
    assert_eq!(st[0].status, "pending");
    assert_eq!(attempts(&app, &ids[0]), Some(0));
    assert!(app.live_holds().is_empty(), "released to the app");
    // Held again and transmitted from the lean process: the attempt is made (lean mode does not block it) and settles like the app's
    // own flush would (this test engine has no identity keys, so it settles as a definite failure), and the hold is gone.
    nse.share_retry(&ids, true).unwrap();
    assert!(app.live_holds().contains_key(&ids[0]));
    let st = rt.block_on(nse.share_transmit(&ids, 5_000));
    assert_ne!(st[0].status, "pending", "{st:?}");
    assert!(app.live_holds().is_empty());
}

#[test]
fn retry_with_a_hold_holds_again() {
    let (d, app, nse) = pair();
    let q = nse.share_queue(&["dm1".into()], &[], Some("x"), &[target("dm1", "dm")], &d.path().join("o"), true).unwrap();
    let id = q[0].message_ids[0].clone();
    nse.share_release(&[id.clone()]);
    app.with_store(|s| repo::set_message_status(s.conn(), &id, "failed", None)).unwrap();
    app.with_store(|s| repo::outbox_remove(s.conn(), &id)).unwrap();
    nse.share_retry(&[id.clone()], true).unwrap();
    assert!(app.live_holds().contains_key(&id));
    assert_eq!(app.share_status(&[id])[0].status, "pending");
}

/// photo-orient: a picture shared into the app is cleaned before it is queued (EXIF rotation baked in, GPS gone), whatever app it came from.
#[test]
fn a_shared_photo_loses_its_metadata_and_gets_upright() {
    let (d, app, _nse) = pair();
    // A 6 x 4 JPEG, then an EXIF segment (orientation 6 + a GPS-looking string) spliced in right after SOI.
    let mut jpg = Vec::new();
    let px = vec![200u8; 6 * 4 * 3];
    jpeg_encoder::Encoder::new(&mut jpg, 90).encode(&px, 6, 4, jpeg_encoder::ColorType::Rgb).unwrap();
    let mut tiff: Vec<u8> = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
    tiff.extend_from_slice(b"GPSLatitude=47.1 SECRET-SHARED-GPS");
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend(tiff);
    let mut spliced = vec![0xFF, 0xD8, 0xFF, 0xE1];
    spliced.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    spliced.extend(app1);
    spliced.extend_from_slice(&jpg[2..]);
    let p = d.path().join("shared.jpg");
    std::fs::write(&p, &spliced).unwrap();
    let f = ShareFile { path: p.to_string_lossy().into(), name: "shared.jpg".into(), mime: "image/jpeg".into(), size: spliced.len() as u64 };
    let out_dir = d.path().join("o");
    let q = app.share_queue(&["dm1".into()], &[f], None, &[target("dm1", "dm")], &out_dir, false).unwrap();
    assert_eq!(q[0].message_ids.len(), 1);
    let mut checked = 0;
    for dir in [d.path().to_path_buf(), out_dir] {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let b = std::fs::read(e.path()).unwrap_or_default();
            if b.starts_with(&[0xFF, 0xD8]) {
                checked += 1;
                assert!(!b.windows(6).any(|w| w == b"SECRET"), "{:?} still carries the metadata", e.path());
                assert_eq!(crate::photo_prep::exif_orientation(&b), 1);
            }
        }
    }
    assert!(checked >= 1);
}

/// A9: the share path fails closed. A picture that cannot be cleaned stops the share and nothing is queued; the kind comes from the bytes.
#[test]
fn a_share_with_a_picture_that_cannot_be_cleaned_is_refused_and_nothing_is_queued() {
    let (d, app, _nse) = pair();
    let out = d.path().join("o");
    let targets = [target("dm1", "dm")];
    // Declared image/jpeg, content is not a picture: refused (it used to go out as it was).
    let bad = d.path().join("bad.jpg");
    std::fs::write(&bad, b"GPSLatitude=47.1 SECRET not a jpeg").unwrap();
    let f = ShareFile { path: bad.to_string_lossy().into(), name: "bad.jpg".into(), mime: "image/jpeg".into(), size: 30 };
    let e = app.share_queue(&["dm1".into()], &[f], None, &targets, &out, false).unwrap_err().to_string();
    assert!(e.contains("Couldn’t remove the location") && e.contains("bad.jpg"), "{e}");
    // A HEIC the platform did not convert (the core cannot clean it): refused, not sent as it is.
    let heic = d.path().join("IMG_1");
    std::fs::write(&heic, [&b"\0\0\0\x18ftypheic\0\0\0\0"[..], b"GPS-SECRET"].concat()).unwrap();
    let f = ShareFile { path: heic.to_string_lossy().into(), name: "IMG_1".into(), mime: "application/octet-stream".into(), size: 30 };
    assert!(app.share_queue(&["dm1".into()], &[f], None, &targets, &out, false).is_err());
    assert!(std::fs::read_dir(&out).map(|r| r.count()).unwrap_or(0) == 0, "no staged copy was made");
}

/// A9: an extensionless JPEG shared with a generic MIME is stripped like any other.
#[test]
fn an_extensionless_shared_jpeg_with_a_generic_mime_is_stripped() {
    let (d, app, _nse) = pair();
    let mut jpg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpg, 90).encode(&vec![200u8; 6 * 4 * 3], 6, 4, jpeg_encoder::ColorType::Rgb).unwrap();
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(b"GPSLatitude=47.1 SECRET-EXTENSIONLESS");
    let mut spliced = vec![0xFF, 0xD8, 0xFF, 0xE1];
    spliced.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    spliced.extend(app1);
    spliced.extend_from_slice(&jpg[2..]);
    let p = d.path().join("IMG_0001");
    std::fs::write(&p, &spliced).unwrap();
    let f = ShareFile { path: p.to_string_lossy().into(), name: "IMG_0001".into(), mime: "application/octet-stream".into(), size: spliced.len() as u64 };
    let out = d.path().join("o");
    let q = app.share_queue(&["dm1".into()], &[f], None, &[target("dm1", "dm")], &out, false).unwrap();
    assert_eq!(q[0].message_ids.len(), 1);
    let mut checked = 0;
    for e in std::fs::read_dir(&out).into_iter().flatten().flatten() {
        let b = std::fs::read(e.path()).unwrap_or_default();
        checked += 1;
        assert!(!b.windows(6).any(|w| w == b"SECRET"), "{:?} still carries the metadata", e.path());
    }
    assert!(checked >= 1);
}

/// Owner rule "nothing breaks": WebM and MKV shares still go out (as they are).
#[test]
fn webm_and_mkv_shares_are_still_queued() {
    let (d, app, _nse) = pair();
    let body = [&[0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81, 0x01][..], b"clip"].concat();
    for (name, mime) in [("clip.webm", "video/webm"), ("clip.mkv", "video/x-matroska")] {
        let p = d.path().join(name);
        std::fs::write(&p, &body).unwrap();
        let f = ShareFile { path: p.to_string_lossy().into(), name: name.into(), mime: mime.into(), size: body.len() as u64 };
        let q = app.share_queue(&["dm1".into()], &[f], None, &[target("dm1", "dm")], &d.path().join("o"), false).unwrap();
        assert_eq!(q[0].message_ids.len(), 1, "{name}");
    }
}
