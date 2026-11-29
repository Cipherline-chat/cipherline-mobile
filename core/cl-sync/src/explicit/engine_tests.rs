//! The explicit-image rules where they meet the engine: every shared-picture upload refuses an explicit picture BEFORE any network
//! call, the outbox labels a chat picture / sticker once and refuses an explicit one in a Block server, the one-time notice, and the
//! settings. The model is not run here (unoptimised it is slow): `engine_ext::score` reads a marker in the test bytes instead; the real
//! model is covered by `tests::classify_a_generated_picture_end_to_end` and the parity tool.
use serde_json::{json, Value};

use super::{copy, engine_ext::UNAVAILABLE_EVENT, Label};
use crate::engine::{Engine, EngineConfig, EngineEvent};

/// An engine whose API is a closed port: anything that reaches the network fails with a network error, so a refusal with OUR words
/// proves the check ran first.
fn engine() -> std::sync::Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: None, db_key: [7; 32],
        api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        // My emojis / stickers keep their sealed files in the media dir (left in the OS temp dir for the process).
        device_name: "t".into(), media_dir: Some(tempfile::tempdir().unwrap().keep()),
    }).unwrap();
    e.ensure_identity().unwrap();
    // `demo-me`: the one account id `dev_seed_server` accepts (the Block test seeds a server layout with it).
    e.with_store(|s| { cl_store::repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "demo-me").unwrap(); cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "d1").unwrap(); });
    e.arc()
}

fn png(marker: &[u8]) -> Vec<u8> {
    let mut v = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    v.extend_from_slice(b"pretend-png-body");
    v.extend_from_slice(marker);
    v
}

fn err_text<T>(r: crate::Result<T>) -> String { match r { Ok(_) => "OK".into(), Err(e) => e.to_string() } }

#[tokio::test(flavor = "multi_thread")]
async fn identity_pictures_are_refused_on_this_device_before_any_upload() {
    let e = engine();
    let bad = png(b"CL-TEST-EXPLICIT");
    for got in [
        err_text(e.set_profile_image(crate::own_profile::ImageKind::Avatar, bad.clone()).await),
        err_text(e.set_profile_image(crate::own_profile::ImageKind::Banner, bad.clone()).await),
        err_text(e.set_group_image("11111111-1111-4111-8111-111111111111", bad.clone()).await),
        err_text(e.set_server_image("s1", "icon", bad.clone(), "image/png").await),
        err_text(e.set_server_image("s1", "banner", bad.clone(), "image/png").await),
    ] {
        assert!(got.contains(copy::IDENTITY_IMAGE_REFUSAL), "{got}");
    }
    // Suggestive stays allowed: the same calls get PAST the check (and then fail on the closed port, with their own words).
    let ok = err_text(e.set_profile_image(crate::own_profile::ImageKind::Avatar, png(b"CL-TEST-SUGGESTIVE")).await);
    assert!(!ok.contains(copy::IDENTITY_IMAGE_REFUSAL), "{ok}");
}

#[tokio::test(flavor = "multi_thread")]
async fn emojis_and_stickers_are_refused_naming_them() {
    let e = engine();
    let bad = png(b"CL-TEST-EXPLICIT");
    assert_eq!(err_text(e.add_my_emoji("Cat", &bad)), format!("{}", crate::SyncError::State(copy::asset_refusal(&["cat".into()], "emoji"))));
    assert!(err_text(e.add_my_sticker("wave", &bad)).contains("\"wave\" looks explicit, so it was not added. A custom sticker is shown to everyone who sees it."));
    assert!(err_text(e.emoji_upload("s1", "party", bad.clone()).await).contains("\"party\" looks explicit, so it was not added. A custom emoji is shown to everyone who sees it."));
    assert!(err_text(e.sticker_upload("s1", "party", "", &[], bad.clone()).await).contains("A custom sticker is shown to everyone who sees it."));
    assert!(err_text(e.create_server_emoji("s1", "party", &bad, "image/png").await).contains("looks explicit"));
    // Nothing was added.
    assert!(e.my_emojis().is_empty() && e.my_stickers().is_empty());
    // A clean or suggestive one goes in.
    assert!(e.add_my_emoji("cat", &png(b"clean")).is_ok());
    assert!(e.add_my_sticker("hi", &png(b"CL-TEST-SUGGESTIVE")).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_cannot_run_fails_open_with_one_notice_ever() {
    let e = engine();
    let mut rx = e.subscribe();
    assert!(e.add_my_emoji("one", &png(b"CL-TEST-UNREADABLE-1")).is_ok(), "fails open");
    assert!(e.add_my_emoji("two", &png(b"CL-TEST-UNREADABLE-2")).is_ok(), "fails open");
    let mut notices = 0;
    while let Ok(ev) = rx.try_recv() {
        if let EngineEvent::Live { name, data_json } = ev { if name == UNAVAILABLE_EVENT { notices += 1; assert!(data_json.contains(copy::UNAVAILABLE_NOTICE)); } }
    }
    assert_eq!(notices, 1, "at most once per device");
    assert_eq!(e.setting(super::UNAVAILABLE_NOTICE_KEY).as_deref(), Some("1"));
}

fn attachment(mime: &str) -> Value {
    json!({ "client_msg_id": "m1", "type": "attachment", "attachment_id": "", "filename": "pic.png", "mime": mime, "byte_size": 3 })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_outbox_labels_chat_pictures_and_stickers_once() {
    let e = engine();
    // Attachment pictures: labelled from their bytes; a video / document is never classified.
    for (marker, want) in [(&b"CL-TEST-EXPLICIT"[..], Some("explicit")), (b"CL-TEST-SUGGESTIVE", Some("suggestive")), (b"clean", None)] {
        let mut v = attachment("image/png");
        e.explicit_label_outgoing("m1", "dm-1", &mut v, Some(&png(marker))).await.unwrap();
        assert_eq!(v.get("explicit").and_then(Value::as_str), want);
    }
    let mut v = attachment("video/mp4");
    e.explicit_label_outgoing("m1", "dm-1", &mut v, Some(&png(b"CL-TEST-EXPLICIT"))).await.unwrap();
    assert!(v.get("explicit").is_none(), "videos are not classified");
    // An already-uploaded attachment (forwarded / retried) keeps what it has.
    let mut v = attachment("image/png");
    v["explicit"] = "suggestive".into();
    e.explicit_label_outgoing("m1", "dm-1", &mut v, None).await.unwrap();
    assert_eq!(v["explicit"], "suggestive");
    // A personal sticker carrying its bytes: labelled, then marked so a retry never scores again.
    let mut st = json!({ "type": "text", "text": "[Sticker: x]", "sticker": { "source": "personal", "id": "abc", "name": "x", "bytes_b64": cl_crypto::encoding::b64(&png(b"CL-TEST-EXPLICIT")) } });
    e.explicit_label_outgoing("m2", "dm-1", &mut st, None).await.unwrap();
    assert_eq!(st["explicit"], "explicit");
    assert_eq!(st["_xchk"], true);
    st["sticker"]["bytes_b64"] = cl_crypto::encoding::b64(&png(b"clean")).into();
    e.explicit_label_outgoing("m2", "dm-1", &mut st, None).await.unwrap();
    assert_eq!(st["explicit"], "explicit", "not re-scored");
    // Plain text never gets a label.
    let mut t = json!({ "type": "text", "text": "hi" });
    e.explicit_label_outgoing("m3", "dm-1", &mut t, None).await.unwrap();
    assert!(t.get("explicit").is_none() && t.get("_xchk").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_server_refuses_an_explicit_picture_at_send_and_only_there() {
    let e = engine();
    e.dev_seed_server("srv-x", 8).unwrap();
    let channel = e.server_layout("srv-x").unwrap().channels.into_iter().find(|c| c.kind == "text").unwrap().channel_id;
    let send = |m: &'static [u8]| { let e = e.clone(); let ch = channel.clone(); async move { let mut v = attachment("image/png"); let r = e.explicit_label_outgoing("m1", &ch, &mut v, Some(&png(m))).await; (r, v) } };
    // No rule: sent with its label.
    let (r, v) = send(b"CL-TEST-EXPLICIT").await;
    assert!(r.is_ok() && v["explicit"] == "explicit");
    // Blur rule: still sent with the label.
    e.set_explicit_server_media("srv-x", Some(json!({ "explicit_blur": "required" })));
    assert!(send(b"CL-TEST-EXPLICIT").await.0.is_ok());
    // Block rule: refused (not retried), with desktop's words; suggestive still goes.
    e.set_explicit_server_media("srv-x", Some(json!({ "explicit_blur": "required", "explicit_action": "block" })));
    let (r, _) = send(b"CL-TEST-EXPLICIT").await;
    assert_eq!(r, Err((false, copy::blocked_upload(&["pic.png".into()]))));
    let (r, v) = send(b"CL-TEST-SUGGESTIVE").await;
    assert!(r.is_ok() && v["explicit"] == "suggestive");
    // The pre-check the composer runs (desktop gateBlockedUploads): names only the explicit picture.
    let dir = tempfile::tempdir().unwrap();
    let (a, b, c) = (dir.path().join("a"), dir.path().join("b"), dir.path().join("c"));
    std::fs::write(&a, png(b"CL-TEST-EXPLICIT")).unwrap();
    std::fs::write(&b, png(b"clean")).unwrap();
    std::fs::write(&c, png(b"CL-TEST-EXPLICIT")).unwrap();
    let files = vec![
        (a.to_string_lossy().into_owned(), "a.png".to_owned(), "image/png".to_owned()),
        (b.to_string_lossy().into_owned(), "b.png".to_owned(), "image/png".to_owned()),
        (c.to_string_lossy().into_owned(), "c.mp4".to_owned(), "video/mp4".to_owned()),
    ];
    assert_eq!(e.explicit_blocked_staged(&channel, files.clone()).await, vec!["a.png".to_owned()]);
    assert!(e.explicit_blocked_staged("dm-1", files.clone()).await.is_empty(), "a DM never takes a server's rule");
    // The members' line, and the rule cleared.
    assert_eq!(e.explicit_rule_line(Some("srv-x"), Some(&channel)), Some(copy::RULE_BLOCK_SUMMARY));
    e.set_explicit_server_media("srv-x", None);
    assert_eq!(e.explicit_rule_line(Some("srv-x"), Some(&channel)), None);
    assert!(e.explicit_blocked_staged(&channel, files).await.is_empty(), "no Block rule: nothing is scored, nothing refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_store_desktops_record_only_when_changed() {
    let e = engine();
    assert_eq!(e.explicit_settings(), super::DEFAULT_SETTINGS);
    assert!(e.setting(super::SETTINGS_KEY).is_none(), "reading writes nothing");
    let s = super::Settings { mode: super::Mode::Servers, level: super::Level::Standard, action: super::Action::Block, blur_profile_images: true };
    e.set_explicit_settings(&s).unwrap();
    assert_eq!(e.explicit_settings(), s);
    let stored: Value = serde_json::from_str(&e.setting(super::SETTINGS_KEY).unwrap()).unwrap();
    assert_eq!(stored, json!({"mode":"servers","blurProfileImages":true,"level":"standard","action":"block"}));
    assert_eq!(Label::parse(&json!("explicit")), Some(Label::Explicit));
}
