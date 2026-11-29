use super::*;
use crate::engine::{Engine, EngineConfig};
use cl_crypto::encoding::b64;
use std::sync::Arc;

const MARK: &[u8] = b"PLAINTEXT-THUMB-MARKER-0123456789";

fn engine(dir: &Path) -> Arc<Engine> {
    Engine::open(EngineConfig {
        db_path: None, db_key: [5; 32],
        api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "test".into(), media_dir: Some(dir.to_path_buf()),
    }).unwrap()
}

fn photo(e: &Engine, msg: &str, att: &str, key: &[u8; 32], state: &str) {
    let content = serde_json::json!({ "type": "attachment", "attachment_id": att, "file_key_b64": b64(key), "mime": "image/jpeg" }).to_string();
    e.with_store(|s| {
        repo::insert_message(s.conn(), &repo::Message {
            id: msg.into(), conversation_id: "c1".into(), author_user_id: Some("u2".into()), author_device_id: None, kind: "attachment".into(), content_json: content,
            body_text: None, sent_at: "2026-01-01T00:00:00Z".into(), order_at: "2026-01-01T00:00:00Z".into(), status: "received".into(), edited_at: None,
            deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }).unwrap();
        repo::ensure_media(s.conn(), &repo::Media { attachment_id: att.into(), message_id: msg.into(), conversation_id: "c1".into(), mime: "image/jpeg".into(), byte_size: 100, state: state.into(), width: None, height: None, error: None }).unwrap();
    });
}

fn files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default()
}

#[test]
fn buckets_round_up_and_clamp() {
    assert_eq!(bucket_for(1), 128);
    assert_eq!(bucket_for(128), 128);
    assert_eq!(bucket_for(129), 256);
    assert_eq!(bucket_for(640), 768);
    assert_eq!(bucket_for(960), 1024);
    assert_eq!(bucket_for(10_000), 1024);
}

#[test]
fn a_thumbnail_round_trips_and_is_ciphertext_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    photo(&e, "m1", "att-1", &[7; 32], "cached");
    assert_eq!(e.media_thumb_get("m1", 320), None, "nothing yet: the caller draws it the slow way");
    e.media_thumb_put("m1", 320, MARK).unwrap();
    assert_eq!(e.media_thumb_get("m1", 320).as_deref(), Some(MARK));
    assert_eq!(e.media_thumb_get("m1", 300).as_deref(), Some(MARK), "same bucket");
    assert_eq!(e.media_thumb_get("m1", 128), None, "another bucket is another file");
    let on_disk = files(&dir.path().join("thumbs"));
    assert_eq!(on_disk.len(), 1);
    let raw = std::fs::read(&on_disk[0]).unwrap();
    assert!(!raw.windows(MARK.len()).any(|w| w == MARK), "no plaintext on disk");
    assert_eq!(raw.len(), 1 + 12 + MARK.len() + 16);
}

#[test]
fn a_thumbnail_is_never_readable_without_the_file_key() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    photo(&e, "m1", "att-1", &[7; 32], "cached");
    e.media_thumb_put("m1", 256, MARK).unwrap();
    let file = std::fs::read(files(&dir.path().join("thumbs"))[0].clone()).unwrap();
    // the right key opens it; any other key (or a flipped bit, or another size's AAD, or another id's) does not
    assert!(open_thumb(&[7; 32], "media", "att-1", 256, &file).is_some());
    assert!(open_thumb(&[8; 32], "media", "att-1", 256, &file).is_none(), "wrong key");
    assert!(open_thumb(&[7; 32], "media", "att-1", 128, &file).is_none(), "another bucket");
    assert!(open_thumb(&[7; 32], "media", "att-2", 256, &file).is_none(), "another attachment");
    assert!(open_thumb(&[7; 32], "avatar", "att-1", 256, &file).is_none(), "another scope");
    let mut bad = file.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(open_thumb(&[7; 32], "media", "att-1", 256, &bad).is_none(), "tampered");
    // a second message that holds the same attachment id under a different key cannot read it either
    let e2 = engine(dir.path());
    photo(&e2, "m9", "att-1", &[9; 32], "cached");
    assert_eq!(e2.media_thumb_get("m9", 256), None);
}

#[test]
fn an_unreadable_or_odd_file_is_just_a_miss() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    photo(&e, "m1", "att-1", &[7; 32], "cached");
    e.media_thumb_put("m1", 256, MARK).unwrap();
    let p = files(&dir.path().join("thumbs"))[0].clone();
    std::fs::write(&p, b"garbage").unwrap();
    assert_eq!(e.media_thumb_get("m1", 256), None);
    std::fs::write(&p, []).unwrap();
    assert_eq!(e.media_thumb_get("m1", 256), None);
    assert_eq!(e.media_thumb_get("no-such-message", 256), None);
    assert!(e.media_thumb_put("m1", 256, &[]).is_err());
    assert!(e.media_thumb_put("m1", 256, &vec![0; MAX_THUMB_BYTES + 1]).is_err());
}

#[test]
fn nothing_is_stored_for_an_upload_in_flight_a_deleted_or_swept_message() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    photo(&e, "up", "local-up", &[1; 32], "uploading");
    photo(&e, "gone", "att-g", &[2; 32], "gone");
    e.media_thumb_put("up", 256, MARK).unwrap();
    e.media_thumb_put("gone", 256, MARK).unwrap();
    assert!(files(&dir.path().join("thumbs")).is_empty());
    assert_eq!(e.media_thumb_get("up", 256), None);
}

#[test]
fn a_path_cannot_leave_the_thumbnail_directory() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    for bad in ["../../core.db", "a/b", "", "a.b"] {
        assert!(e.media_thumb_path(bad, 256).is_none(), "{bad:?}");
        assert!(e.avatar_thumb_path(bad, 256).is_none(), "{bad:?}");
    }
    assert_eq!(e.media_thumb_path("att-1", 256).unwrap(), dir.path().join("thumbs").join("att-1.256.thm"));
}

#[test]
fn dropping_a_message_files_removes_its_thumbnails() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    photo(&e, "m1", "att-1", &[7; 32], "cached");
    e.media_thumb_put("m1", 128, MARK).unwrap();
    e.media_thumb_put("m1", 512, MARK).unwrap();
    assert_eq!(files(&dir.path().join("thumbs")).len(), 2);
    e.drop_media_files("m1", "{}");
    assert!(files(&dir.path().join("thumbs")).is_empty());
}

#[test]
fn the_cache_is_trimmed_oldest_first_past_its_allowance() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..10u8 {
        let p = dir.path().join(format!("a{i}.256.thm"));
        std::fs::write(&p, vec![0u8; 100]).unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + i as u64);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
    }
    std::fs::write(dir.path().join("keep.enc"), vec![0u8; 5000]).unwrap();
    assert_eq!(prune_dir(dir.path(), 1000), 0, "at the allowance: nothing");
    let freed = prune_dir(dir.path(), 900);
    assert_eq!(freed, 300, "1000 bytes, allowance 900: trimmed to 80 % (720), so the three oldest go; the .enc file is not counted");
    assert!(!dir.path().join("a0.256.thm").exists() && !dir.path().join("a1.256.thm").exists() && !dir.path().join("a2.256.thm").exists());
    assert!(dir.path().join("a3.256.thm").exists());
    assert!(dir.path().join("a9.256.thm").exists());
    assert!(dir.path().join("keep.enc").exists(), "ciphertext caches are never touched");
}

fn avatar(e: &Engine, user: &str, id: &str, key: Option<&[u8; 32]>) {
    e.with_store(|s| {
        repo::set_user_avatar(s.conn(), user, Some(id)).unwrap();
        if let Some(k) = key { repo::meta_set(s.conn(), &crate::avatars::key_meta(id), &format!("{}.{}", b64(k), b64(&[0u8; 12]))).unwrap(); }
    });
}

#[test]
fn avatar_thumbnails_come_back_in_one_batch_with_their_ids() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    avatar(&e, "u1", "av-1", Some(&[3; 32]));
    avatar(&e, "u2", "av-2", None);
    e.with_store(|s| repo::set_user_avatar(s.conn(), "u3", None).unwrap());
    e.avatar_thumb_put("av-1", 96, MARK).unwrap();
    e.avatar_thumb_put("av-2", 96, MARK).unwrap(); // no key yet: a no-op
    let got = e.avatar_thumbs(&["u1".into(), "u2".into(), "u3".into(), "ghost".into()], 96);
    assert_eq!(got.iter().map(|g| (g.user_id.as_str(), g.avatar_id.as_deref(), g.thumb.is_some())).collect::<Vec<_>>(),
        vec![("u1", Some("av-1"), true), ("u2", Some("av-2"), false), ("u3", None, false), ("ghost", None, false)]);
    assert_eq!(got[0].thumb.as_deref(), Some(MARK));
    // on disk it is ciphertext, and a CHANGED picture (new id) never gets the old thumbnail
    let raw = std::fs::read(files(&dir.path().join("avatars"))[0].clone()).unwrap();
    assert!(!raw.windows(MARK.len()).any(|w| w == MARK));
    avatar(&e, "u1", "av-1b", Some(&[3; 32]));
    assert_eq!(e.avatar_thumbs(&["u1".into()], 96)[0].thumb, None);
}

#[test]
fn an_avatar_thumbnail_needs_its_own_key() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    avatar(&e, "u1", "av-1", Some(&[3; 32]));
    e.avatar_thumb_put("av-1", 96, MARK).unwrap();
    // the same file under a different stored key is unreadable
    avatar(&e, "u1", "av-1", Some(&[4; 32]));
    assert_eq!(e.avatar_thumbs(&["u1".into()], 96)[0].thumb, None);
}

/// Before / after for the owner's "no full decrypt on re-open": what `fetch_media` does to show one 4 MB photo (read the whole ciphertext, AES-GCM
/// open, SHA-256 of the plaintext, copy) against one thumbnail read. Prints the medians (`cargo test -p cl-sync media_thumb -- --nocapture`).
#[test]
fn a_thumbnail_read_is_far_cheaper_than_the_full_decrypt() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    let key = [7u8; 32];
    photo(&e, "m1", "att-1", &key, "cached");
    let plain = vec![0xA5u8; 4 * 1024 * 1024];
    let (ct, _iv) = blob::encrypt_blob(&key, &plain).unwrap();
    let enc = dir.path().join("att-1.enc");
    std::fs::write(&enc, &ct).unwrap();
    let thumb: Vec<u8> = (0..60_000u32).map(|i| (i % 251) as u8).collect();
    e.media_thumb_put("m1", 1024, &thumb).unwrap();
    let med = |mut v: Vec<f64>| { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[v.len() / 2] };
    let full = med((0..9).map(|_| {
        let t = std::time::Instant::now();
        let ct = std::fs::read(&enc).unwrap();
        let (iv, body) = (&[0u8; 12][..], &ct[..]);
        let _ = (iv, body);
        let iv = from_b64(&b64(&_iv)).unwrap();
        let p = blob::decrypt_blob(&key, &iv, &ct).unwrap();
        let _h = Sha256::digest(&p[..]);
        let _copy = p.to_vec();
        t.elapsed().as_secs_f64() * 1000.0
    }).collect());
    let small = med((0..9).map(|_| {
        let t = std::time::Instant::now();
        let got = e.media_thumb_get("m1", 1024).unwrap();
        assert_eq!(got.len(), thumb.len());
        t.elapsed().as_secs_f64() * 1000.0
    }).collect());
    println!("PERF-C core: full fetch_media path for a 4 MiB photo = {full:.2} ms; thumbnail read (60 KB) = {small:.2} ms; {:.0}x", full / small);
    assert!(small < full);
}
