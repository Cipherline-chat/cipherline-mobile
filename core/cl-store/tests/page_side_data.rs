//! perf-1: the batched per-message lookups answer exactly what the single-message ones do, and are far cheaper
//! (`cargo test -p cl-store --release --test page_side_data -- --nocapture` prints the timings).
use cl_store::repo::{self, Conversation, Media, Message};
use cl_store::Store;
use std::time::Instant;
use zeroize::Zeroizing;

fn seeded(n: usize, pins: usize) -> (Store, Vec<String>) {
    let store = Store::open_in_memory(&Zeroizing::new([9u8; 32])).unwrap();
    let c = store.conn();
    repo::upsert_conversation(c, &Conversation { id: "c1".into(), kind: "dm".into(), title: None, other_user_id: Some("u2".into()), created_at: "2026-01-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap();
    let mut ids = Vec::new();
    c.execute_batch("BEGIN").unwrap();
    for i in 0..n {
        let id = format!("m{i:05}");
        let order = format!("2026-01-01T00:{:02}:{:02}.{:03}Z", (i / 3600) % 60, (i / 60) % 60, i % 60 * 10);
        repo::insert_message(c, &Message {
            id: id.clone(), conversation_id: "c1".into(), author_user_id: Some(if i % 2 == 0 { "u1" } else { "u2" }.into()), author_device_id: None,
            kind: if i % 12 == 8 { "attachment" } else { "text" }.into(), content_json: "{}".into(), body_text: Some(format!("message {i}")),
            sent_at: order.clone(), order_at: order, status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }).unwrap();
        if i % 12 == 9 { repo::set_reaction(c, &id, "u1", "👍", true).unwrap(); repo::set_reaction(c, &id, "u2", "👍", true).unwrap(); repo::set_reaction(c, &id, "u2", "🎉", true).unwrap(); }
        if i % 12 == 8 {
            repo::ensure_media(c, &Media { attachment_id: format!("a{i}"), message_id: id.clone(), conversation_id: "c1".into(), mime: "image/png".into(), byte_size: 10, state: "ready".into(), width: Some(4), height: Some(3), error: None }).unwrap();
        }
        if i % 7 == 0 { repo::set_saved(c, &id, false, 1000 + i as i64).unwrap(); }
        ids.push(id);
    }
    // Pins in other conversations too: the single lookup scans them all.
    for p in 0..pins { repo::apply_pin_op(c, if p % 3 == 0 { "c1" } else { "other" }, &format!("m{:05}", p * 5 % n.max(1)), true, 10 + p as i64).unwrap(); }
    c.execute_batch("COMMIT").unwrap();
    (store, ids)
}

#[test]
fn batched_lookups_equal_the_single_ones() {
    let (store, ids) = seeded(900, 60);
    let c = store.conn();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let reacts = repo::reactions_for(c, &refs).unwrap();
    let pinned = repo::pinned_among(c, &refs).unwrap();
    let unsaved = repo::unsaved_at_for(c, &refs).unwrap();
    let media = repo::media_for_messages(c, &refs).unwrap();
    let mut with_reactions = 0;
    for id in &ids {
        assert_eq!(reacts.get(id).cloned().unwrap_or_default(), repo::reactions(c, id).unwrap(), "reactions of {id}");
        assert_eq!(pinned.contains(id), repo::is_pinned(c, id).unwrap(), "pinned {id}");
        assert_eq!(unsaved.get(id).copied(), repo::unsaved_at(c, id).unwrap(), "unsaved_at {id}");
        assert_eq!(media.get(id).cloned(), repo::media_for_message(c, id).unwrap(), "media {id}");
        if reacts.contains_key(id) { with_reactions += 1; }
    }
    assert!(with_reactions > 50 && !pinned.is_empty() && !unsaved.is_empty() && !media.is_empty(), "the fixture must exercise every lookup");
}

#[test]
fn an_empty_or_unknown_id_list_is_fine_and_a_big_one_is_chunked() {
    let (store, ids) = seeded(1300, 10);
    let c = store.conn();
    assert!(repo::reactions_for(c, &[]).unwrap().is_empty());
    assert!(repo::pinned_among(c, &["nope"]).unwrap().is_empty());
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();   // 1300 ids = 4 statements of <= 400
    assert_eq!(repo::media_for_messages(c, &refs).unwrap().len(), ids.iter().enumerate().filter(|(i, _)| i % 12 == 8).count());
}

#[test]
fn page_timing_single_vs_batched() {
    let (store, ids) = seeded(600, 150);
    let c = store.conn();
    let page: Vec<&str> = ids[ids.len() - 120..].iter().map(String::as_str).collect();
    let t = Instant::now();
    for _ in 0..20 { for id in &page { let _ = repo::reactions(c, id).unwrap(); let _ = repo::is_pinned(c, id).unwrap(); let _ = repo::unsaved_at(c, id).unwrap(); let _ = repo::media_for_message(c, id).unwrap(); } }
    let single = t.elapsed() / 20;
    let t = Instant::now();
    for _ in 0..20 { let _ = repo::reactions_for(c, &page).unwrap(); let _ = repo::pinned_among(c, &page).unwrap(); let _ = repo::unsaved_at_for(c, &page).unwrap(); let _ = repo::media_for_messages(c, &page).unwrap(); }
    let batched = t.elapsed() / 20;
    println!("120-message page, side data: per-message {single:?} -> batched {batched:?}");
}

/// perf-2: the page read that also returns each row's unsaved-at equals `messages_before` + `unsaved_at_for`, for the newest page and an older one.
#[test]
fn page_with_unsaved_equals_page_plus_unsaved_lookup() {
    let (store, _ids) = seeded(400, 20);
    let c = store.conn();
    for before in [None, Some("2026-01-01T00:03:00.000Z")] {
        let plain = repo::messages_before(c, "c1", before, 120).unwrap();
        let (with, unsaved) = repo::messages_before_with_unsaved(c, "c1", before, 120).unwrap();
        assert_eq!(plain, with);
        let ids: Vec<&str> = plain.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(unsaved, repo::unsaved_at_for(c, &ids).unwrap());
    }
    let (_, unsaved) = repo::messages_before_with_unsaved(c, "c1", None, 400).unwrap();
    assert!(!unsaved.is_empty(), "the fixture must include rows with an unsaved-at");
}
