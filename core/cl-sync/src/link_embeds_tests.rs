//! Parity with desktop `packages/shared/link-embeds.ts` (ece717be4): every vector in
//! test-vectors/link-embeds.json was produced by RUNNING the desktop TypeScript
//! (test-vectors/link-embeds.gen.mjs), plus the desktop vitest cases ported by hand.
use super::*;
use serde_json::json;

fn vectors() -> Value { serde_json::from_str(include_str!("../../../test-vectors/link-embeds.json")).unwrap() }
fn urls(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }
const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const NONCE: &str = "BBBBBBBBBBBBBBBB";
const ID: &str = "0b3c7a9e-1f2d-4c5b-8a6e-9d0f1e2a3b4c";

#[test]
fn single_embeds_clean_exactly_like_desktop() {
    let v = vectors();
    let rows = v["singles"].as_array().unwrap();
    assert!(rows.len() > 60);
    let mut kept = 0;
    for r in rows {
        let got = sanitize_link_embed(&r["input"]).unwrap_or(Value::Null);
        // Byte-identical JSON: same keys, same order, same number format.
        assert_eq!(serde_json::to_string(&got).unwrap(), serde_json::to_string(&r["output"]).unwrap(), "input {}", r["input"]);
        if !got.is_null() { kept += 1; }
    }
    assert!(kept > 30 && kept < rows.len() - 10, "positive control: some kept ({kept}), some dropped");
}

#[test]
fn lists_tie_to_the_text_cap_and_count_bytes_like_desktop() {
    for r in vectors()["lists"].as_array().unwrap() {
        let u: Vec<String> = r["urls"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect();
        let got = sanitize_link_embeds(Some(&r["raw"]), &u);
        assert_eq!(Value::Array(got), r["output"], "urls {u:?}");
    }
}

#[test]
fn edits_reports_and_attachment_ids_match_desktop() {
    let v = vectors();
    for r in v["edits"].as_array().unwrap() {
        let mut c = r["content"].clone();
        with_edit(&mut c, &r["edit"]);
        assert_eq!(c, r["output"], "edit {}", r["edit"]);
    }
    for r in v["reports"].as_array().unwrap() {
        assert_eq!(report_text(r["embeds"].as_array().unwrap()), r["output"].as_str().unwrap());
    }
    for r in v["attachment_ids"].as_array().unwrap() {
        assert_eq!(json!(attachment_ids(Some(&r["embeds"]))), r["output"]);
    }
}

// ── desktop vitest cases (linkEmbedContract.test.ts / .phase4.test.ts), through the reader's own link finder ──

fn card(url: &str) -> Value { json!({ "url": url, "kind": "card", "title": "A page" }) }

#[test]
fn a_forged_embed_for_an_invisible_link_is_dropped() {
    let text = "look https://news.example/a and https://b.example/x";
    let u = crate::format::plain::embed_urls_of(text);
    let out = sanitize_link_embeds(Some(&json!([card("https://b.example/x"), card("https://news.example/a")])), &u);
    assert_eq!(out.iter().map(|e| e["url"].as_str().unwrap()).collect::<Vec<_>>(), ["https://b.example/x", "https://news.example/a"]);
    // POSITIVE CONTROL: the same card is kept for a visible link and dropped for an invisible one.
    let forged = json!({ "url": "https://phish.example/login", "kind": "card", "title": "Your bank", "description": "Sign in" });
    assert!(sanitize_link_embeds(Some(&json!([forged.clone()])), &u).is_empty());
    assert_eq!(sanitize_link_embeds(Some(&json!([forged, card("https://news.example/a")])), &u).len(), 1);
}

#[test]
fn a_link_the_reader_does_not_embed_gets_no_sender_card() {
    for t in ["||https://news.example/a||", "`https://news.example/a`", "<https://news.example/a>", "```\nhttps://news.example/a\n```"] {
        assert!(sanitize_link_embeds(Some(&json!([card("https://news.example/a")])), &crate::format::plain::embed_urls_of(t)).is_empty(), "{t}");
    }
    // A masked link embeds its real destination.
    assert_eq!(sanitize_link_embeds(Some(&json!([card("https://news.example/a")])), &crate::format::plain::embed_urls_of("[read](https://news.example/a)")).len(), 1);
}

#[test]
fn content_level_reader_and_remove_embed() {
    let c = json!({ "type": "text", "text": "a https://a.example/ b https://b.example/", "embeds": [card("https://a.example/"), card("https://b.example/"), card("https://c.example/")] });
    assert_eq!(embeds_of_content(&c).len(), 2);
    let left = without_embed(&c, "https://a.example/");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["url"], "https://b.example/");
    assert!(embeds_of_content(&json!({ "type": "text", "text": "https://a.example/" })).is_empty());
    // After an edit that drops the link, its card is gone even though the edit kept `embeds` (absent = keep).
    let mut edited = c.clone();
    edited["text"] = "only https://b.example/ now".into();
    with_edit(&mut edited, &json!({ "type": "edit", "text": "only https://b.example/ now" }));
    assert_eq!(embeds_of_content(&edited).iter().map(|e| e["url"].as_str().unwrap()).collect::<Vec<_>>(), ["https://b.example/"]);
}

#[test]
fn franking_body_is_text_plus_the_valid_embeds() {
    install_franking_hook();
    let e = json!({ "url": "https://a.example/", "kind": "card", "title": "T", "site": "S", "thumb": { "mime": "image/webp", "width": 640, "height": 335, "attachment_id": ID, "file_key_b64": KEY, "file_nonce_b64": NONCE, "byte_size": 40000 } });
    let c = json!({ "type": "text", "text": "see https://a.example/", "embeds": [e, card("https://forged.example/")] });
    let (_, body) = cl_crypto::franking::frank_body(&c).unwrap();
    assert_eq!(body, format!("see https://a.example/\n\n[Link preview: https://a.example/]\nSite: S\nTitle: T\nPicture: attachment {ID}"));
    // No valid embed: the bare text (what an older client commits).
    let bare = json!({ "type": "text", "text": "see https://a.example/", "embeds": [card("https://forged.example/")] });
    assert_eq!(cl_crypto::franking::frank_body(&bare).unwrap().1, "see https://a.example/");
    assert_eq!(cl_crypto::franking::frank_body(&json!({ "type": "edit", "target_id": "x", "text": "see https://a.example/", "embeds": [card("https://a.example/")] })).unwrap().1,
        "see https://a.example/\n\n[Link preview: https://a.example/]\nTitle: A page");
}

#[test]
fn clean_text_and_helpers() {
    let s = |v: &str, m| clean_embed_text(Some(&json!(v)), m);
    assert_eq!(s("  a\n\tb  ", 10).as_deref(), Some("a b"));
    assert_eq!(s("", 10), None);
    assert_eq!(clean_embed_text(Some(&json!(5)), 10), None);
    assert_eq!(s("abcdefghijkl", 5).as_deref(), Some("abcd…"));
    assert_eq!(s("<b>Hi</b>\u{202e}\u{0} there", 50).as_deref(), Some("<b>Hi</b> there"), "plain text, never markup");
    assert_eq!(base64_decoded_length("AAAA"), Some(3));
    assert_eq!(base64_decoded_length("AA=="), Some(1));
    assert_eq!(base64_decoded_length("===="), None);
    assert_eq!(base64_decoded_length("A==="), None);
    assert!(image_magic_matches("image/png", &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0]));
    assert!(image_magic_matches("image/jpeg", &[0xff, 0xd8, 0xff, 0xe0]));
    assert!(image_magic_matches("image/webp", b"RIFF\x10\0\0\0WEBPVP8 "));
    assert!(!image_magic_matches("image/webp", &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), "a PNG declared as WebP is no picture");
    assert!(!image_magic_matches("image/png", b"<svg xmlns"));
    assert_eq!(sanitize_instant(Some(&json!("2026-02-31T00:00Z")), 1_900_000_000_000).as_deref(), Some("2026-03-03T00:00:00Z"));
    assert_eq!(sanitize_instant(Some(&json!("2026-11-12T24:00Z")), 1_900_000_000_000).as_deref(), Some("2026-11-13T00:00:00Z"));
    assert_eq!(sanitize_instant(Some(&json!("2026-11-12T04:22:27.05Z")), 1_900_000_000_000).as_deref(), Some("2026-11-12T04:22:27.050Z"));
    assert_eq!(sanitize_instant(Some(&json!("2026-11-12T23:60Z")), 1_900_000_000_000), None);
    assert_eq!(sanitize_instant(Some(&json!("2026-11-20T00:00Z")), 1_763_000_000_000), None, "not from the future");
    let _ = urls(&[]);
}

// ── 2026-11-23 fixes + page snapshots (desktop embeds-page-snapshots @ 0d02b5085) ──

#[test]
fn embeds_only_edits_path_labels_and_site_letters_match_desktop() {
    let v = vectors();
    let rows = v["embeds_only"].as_array().unwrap();
    for r in rows {
        assert_eq!(is_embeds_only_edit(&r["before"], &r["after"], &r["edit"]), r["output"].as_bool().unwrap(), "{}", r["name"]);
    }
    assert!(rows.iter().any(|r| r["output"] == true) && rows.iter().any(|r| r["output"] == false), "positive and negative cases");
    for r in v["path_labels"].as_array().unwrap() {
        assert_eq!(link_path_label(r["url"].as_str().unwrap()), r["output"].as_str().unwrap(), "{}", r["url"]);
    }
    for r in v["site_letters"].as_array().unwrap() {
        assert_eq!(site_letter(r["label"].as_str().unwrap()), r["output"].as_str().unwrap(), "{:?}", r["label"]);
    }
}

#[test]
fn the_minimal_card_is_a_card_with_only_its_site() {
    let u = urls(&["https://a.example/x"]);
    let out = sanitize_link_embeds(Some(&json!([{ "url": "https://a.example/x", "kind": "card", "site": "a.example" }])), &u);
    assert_eq!(out.len(), 1);
    // Only a CARD may be minimal; a video with nothing to play is still no embed.
    assert!(sanitize_link_embeds(Some(&json!([{ "url": "https://a.example/x", "kind": "video", "site": "a.example" }])), &u).is_empty());
}

/// A late preview (embeds-only edit) is stored without "(edited)"; a real edit, or the same edit without the flag, is marked.
#[test]
fn store_edit_leaves_a_late_preview_unmarked_and_marks_every_other_edit() {
    use cl_store::repo;
    let st = cl_store::Store::open_in_memory(&[7u8; 32]).unwrap();
    let c = st.conn();
    repo::ensure_conversation(c, "cv", "2026-11-23T00:00:00Z").unwrap();
    let before = json!({ "type": "text", "text": "see https://a.example/", "client_msg_id": "m1" });
    let insert = |id: &str| repo::insert_message(c, &repo::Message {
        id: id.into(), conversation_id: "cv".into(), author_user_id: Some("u".into()), author_device_id: None, kind: "text".into(),
        content_json: before.to_string(), body_text: Some("see https://a.example/".into()), sent_at: "t".into(), order_at: "t".into(),
        status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
    }).unwrap();
    for id in ["late", "noflag", "words"] { insert(id); }
    let mut after = before.clone();
    after["embeds"] = json!([card("https://a.example/")]);
    let late = json!({ "type": "edit", "target_id": "late", "text": "see https://a.example/", "embeds": [card("https://a.example/")], "embeds_only": true });
    assert!(store_edit(c, "cv", "late", "u", &before.to_string(), &after, "see https://a.example/", &late, "t2").unwrap());
    let noflag = json!({ "type": "edit", "target_id": "noflag", "text": "see https://a.example/", "embeds": [card("https://a.example/")] });
    assert!(store_edit(c, "cv", "noflag", "u", &before.to_string(), &after, "see https://a.example/", &noflag, "t2").unwrap());
    let mut words = after.clone();
    words["text"] = "changed https://a.example/".into();
    assert!(store_edit(c, "cv", "words", "u", &before.to_string(), &words, "changed https://a.example/", &late, "t2").unwrap());
    let edited = |id: &str| repo::message(c, id).unwrap().unwrap().edited_at;
    assert_eq!(edited("late"), None, "a late preview is not an edit");
    assert!(repo::message(c, "late").unwrap().unwrap().content_json.contains("\"embeds\""), "but its preview is stored");
    assert!(edited("noflag").is_some(), "no flag = an ordinary edit");
    assert!(edited("words").is_some(), "the flag never hides a change to the words");
}
