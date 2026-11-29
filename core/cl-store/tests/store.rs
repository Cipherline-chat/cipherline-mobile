use cl_store::repo::{self, Message, OutboxItem, StoredPrekey};
use cl_store::{Store, StoreError};
use zeroize::Zeroizing;

fn msg(id: &str, order: &str, placeholder: bool) -> Message {
    Message {
        id: id.into(),
        conversation_id: "c1".into(),
        author_user_id: Some("u1".into()),
        author_device_id: Some("d1".into()),
        kind: "text".into(),
        content_json: format!(r#"{{"type":"text","text":"{id}"}}"#),
        body_text: Some(id.into()),
        sent_at: order.into(),
        order_at: order.into(),
        status: "received".into(),
        edited_at: None,
        deleted: false,
        placeholder,
        saved: false,
        reply_to_id: None,
    }
}

#[test]
fn file_is_encrypted_and_needs_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cl.db");
    {
        let s = Store::open(&path, &[7; 32]).unwrap();
        repo::meta_set(s.conn(), "user_id", "secret-user-id-marker").unwrap();
    }
    // No plaintext on disk, not even the SQLite header.
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.starts_with(b"SQLite format 3"));
    assert!(!raw.windows(21).any(|w| w == b"secret-user-id-marker"));
    assert!(matches!(Store::open(&path, &[8; 32]), Err(StoreError::BadKey)));
    let s = Store::open(&path, &[7; 32]).unwrap();
    assert_eq!(repo::meta_get(s.conn(), "user_id").unwrap().as_deref(), Some("secret-user-id-marker"));
}

#[test]
fn messages_dedupe_and_placeholders_are_replaced() {
    let mut s = Store::open_in_memory(&[1; 32]).unwrap();
    repo::ensure_conversation(s.conn(), "c1", "2026-01-01T00:00:00.000Z").unwrap();
    assert!(repo::insert_message(s.conn(), &msg("m1", "2026-01-01T00:00:01.000Z", true)).unwrap());
    assert!(!repo::insert_message(s.conn(), &msg("m1", "2026-01-01T00:00:01.000Z", true)).unwrap());
    assert!(repo::insert_message(s.conn(), &msg("m1", "2026-01-01T00:00:01.000Z", false)).unwrap());
    assert!(!repo::insert_message(s.conn(), &msg("m1", "2026-01-01T00:00:01.000Z", true)).unwrap());
    assert!(!repo::message(s.conn(), "m1").unwrap().unwrap().placeholder);
    s.tx(|c| {
        repo::insert_message(c, &msg("m3", "2026-01-01T00:00:03.000Z", false))?;
        repo::insert_message(c, &msg("m2", "2026-01-01T00:00:02.000Z", false))?;
        Ok(())
    })
    .unwrap();
    let ids: Vec<String> = repo::messages(s.conn(), "c1", 2).unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["m2", "m3"]);
    assert_eq!(repo::conversations(s.conn()).unwrap()[0].last_order_at.as_deref(), Some("2026-01-01T00:00:03.000Z"));

    // Only the author may edit or delete.
    assert!(!repo::apply_edit(s.conn(), "c1", "m2", "someone-else", "{}", "x", "t").unwrap());
    assert!(repo::apply_edit(s.conn(), "c1", "m2", "u1", r#"{"type":"text","text":"new"}"#, "new", "t").unwrap());
    assert!(!repo::apply_edit(s.conn(), "other-conv", "m2", "u1", "{}", "x", "t").unwrap());
    repo::set_reaction(s.conn(), "m3", "u2", "👍", true).unwrap();
    // A member who is not the author, and a delete aimed at another conversation, change nothing (I-06): reactions stay.
    assert!(!repo::apply_delete(s.conn(), "c1", "m3", "someone-else").unwrap());
    assert!(!repo::apply_delete(s.conn(), "other-conv", "m3", "u1").unwrap());
    assert_eq!(repo::reactions(s.conn(), "m3").unwrap().len(), 1, "reactions survive a delete by a non-author");
    assert!(repo::apply_delete(s.conn(), "c1", "m3", "u1").unwrap());
    assert!(repo::reactions(s.conn(), "m3").unwrap().is_empty());
    // Deleted messages leave the feed (desktop: no tombstone).
    let ids: Vec<String> = repo::messages(s.conn(), "c1", 10).unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["m1", "m2"]);
    // Paging: the page before m2 is m1.
    let older = repo::messages_before(s.conn(), "c1", Some("2026-01-01T00:00:02.000Z"), 10).unwrap();
    assert_eq!(older.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m1"]);
    repo::set_saved(s.conn(), "m1", true, 0).unwrap();
    assert!(repo::message(s.conn(), "m1").unwrap().unwrap().saved);
    repo::upsert_user(s.conn(), "u1", Some("alice"), None).unwrap();
    repo::upsert_user(s.conn(), "u1", None, Some("Alice A.")).unwrap();
    assert_eq!(repo::user_name(s.conn(), "u1").unwrap().as_deref(), Some("Alice A."));
}

#[test]
fn a_failed_transaction_leaves_nothing() {
    let mut s = Store::open_in_memory(&[1; 32]).unwrap();
    let r: cl_store::Result<()> = s.tx(|c| {
        repo::meta_set(c, "a", "1")?;
        Err(StoreError::Invalid("boom".into()))
    });
    assert!(r.is_err());
    assert_eq!(repo::meta_get(s.conn(), "a").unwrap(), None);
}

#[test]
fn prekeys_outbox_and_ledgers() {
    let s = Store::open_in_memory(&[1; 32]).unwrap();
    for id in [1, 2] {
        let k = StoredPrekey { id, private: Zeroizing::new([id as u8; 32]), pub_b64: format!("p{id}"), sig_b64: Some("s".into()) };
        repo::put_prekey(s.conn(), "spk", &k, 0).unwrap();
    }
    assert_eq!(repo::signed_prekeys(s.conn()).unwrap().iter().map(|k| k.id).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(repo::max_prekey_id(s.conn(), "otp").unwrap(), 0);

    let item = OutboxItem { id: "o1".into(), conversation_id: "c1".into(), content_json: "{}".into(), sent_at: "t".into(), attempts: 0 };
    repo::outbox_put(s.conn(), &item, 1000).unwrap();
    assert_eq!(repo::outbox_due(s.conn(), 1000).unwrap().len(), 1);
    repo::outbox_failed(s.conn(), "o1", 1000).unwrap();
    assert!(repo::outbox_due(s.conn(), 2999).unwrap().is_empty());
    assert_eq!(repo::outbox_due(s.conn(), 3000).unwrap()[0].attempts, 1);
    repo::outbox_retry_now(s.conn(), 1).unwrap();
    assert_eq!(repo::outbox_next_due(s.conn()).unwrap(), Some(1));
    repo::outbox_remove(s.conn(), "o1").unwrap();
    assert_eq!(repo::outbox_next_due(s.conn()).unwrap(), None);

    assert!(!repo::eph_seen(s.conn(), "e").unwrap());
    repo::eph_mark(s.conn(), "e", 0).unwrap();
    assert!(repo::eph_seen(s.conn(), "e").unwrap());
    repo::set_pin(s.conn(), "u", "d", "K1", 0).unwrap();
    repo::set_pin(s.conn(), "u", "d", "K2", 0).unwrap();
    assert_eq!(repo::pin(s.conn(), "u", "d").unwrap().as_deref(), Some("K1"), "first pin wins");
}

#[test]
fn a_retrying_message_holds_back_later_messages_of_its_conversation() {
    let s = Store::open_in_memory(&[1; 32]).unwrap();
    let put = |id: &str, conv: &str, at: &str, json: &str| {
        repo::outbox_put(s.conn(), &OutboxItem { id: id.into(), conversation_id: conv.into(), content_json: json.into(), sent_at: at.into(), attempts: 0 }, 1000).unwrap();
    };
    put("m1", "c1", "2026-01-01T00:00:00.001Z", r#"{"type":"text","text":"one"}"#);
    put("m2", "c1", "2026-01-01T00:00:00.002Z", r#"{"type":"text","text":"two"}"#);
    put("o1", "c2", "2026-01-01T00:00:00.003Z", r#"{"type":"text","text":"other chat"}"#);
    repo::outbox_failed(s.conn(), "m1", 1000).unwrap(); // m1 backs off (e.g. a 429)
    let due: Vec<String> = repo::outbox_due(s.conn(), 1500).unwrap().into_iter().map(|o| o.id).collect();
    assert_eq!(due, ["o1"], "m2 must wait behind m1 so it cannot overtake it; other chats flow");
    let due: Vec<String> = repo::outbox_due(s.conn(), 10_000).unwrap().into_iter().map(|o| o.id).collect();
    assert_eq!(due, ["m1", "m2", "o1"]);
}

#[test]
fn a_retrying_reaction_does_not_block_messages() {
    let s = Store::open_in_memory(&[1; 32]).unwrap();
    let put = |id: &str, at: &str, json: &str| {
        repo::outbox_put(s.conn(), &OutboxItem { id: id.into(), conversation_id: "c1".into(), content_json: json.into(), sent_at: at.into(), attempts: 0 }, 1000).unwrap();
    };
    put("r1", "2026-01-01T00:00:00.001Z", r#"{"type":"reaction","target_id":"x","emoji":"+1","action":"add"}"#);
    put("m1", "2026-01-01T00:00:00.002Z", r#"{"type":"text","text":"hi"}"#);
    repo::outbox_failed(s.conn(), "r1", 1000).unwrap();
    let due: Vec<String> = repo::outbox_due(s.conn(), 1500).unwrap().into_iter().map(|o| o.id).collect();
    assert_eq!(due, ["m1"]);
}

/// Owner rule: a reaction is never an unread item. It mutates the pill of its target and nothing else: unread count, notify
/// candidates and list order are what they were before it (so a conversation that read as fully read still does).
#[test]
fn a_reaction_changes_neither_unread_nor_notify_candidates_nor_order() {
    for kind in ["dm", "group"] {
        let s = Store::open_in_memory(&[1; 32]).unwrap();
        repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c1".into(), kind: kind.into(), title: None, other_user_id: None, created_at: "2026-01-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap();
        assert!(repo::insert_message(s.conn(), &msg("mine", "2026-01-01T00:00:01.000Z", false)).unwrap());
        s.conn().execute("UPDATE conversations SET read_at = '2026-01-01T00:00:01.000Z' WHERE id = 'c1'", []).unwrap();
        let snap = |s: &Store| (repo::unread_count(s.conn(), "c1", "me").unwrap(), repo::notify_candidates(s.conn(), "me").unwrap(),
            repo::conversations(s.conn()).unwrap().into_iter().find(|c| c.id == "c1").unwrap().last_order_at);
        let before = snap(&s);
        assert_eq!(before.0, 0);
        repo::set_reaction(s.conn(), "mine", "u1", "👍", true).unwrap();
        assert_eq!(snap(&s), before, "{kind}: an added reaction leaves everything as it was");
        repo::set_reaction(s.conn(), "mine", "u1", "👍", false).unwrap();
        assert_eq!(snap(&s), before, "{kind}: a removed reaction too");
    }
}

/// The streamed search returns exactly what "load the whole conversation, reverse, filter, take" did: newest first, placeholders and
/// deleted rows out, rows with no text out, stops at the limit.
#[test]
fn search_newest_first_matches_the_old_load_everything_filter() {
    let s = Store::open_in_memory(&[1; 32]).unwrap();
    repo::ensure_conversation(s.conn(), "c1", "2026-01-01T00:00:00.000Z").unwrap();
    for i in 0..60u32 {
        let mut m = msg(&format!("m{i:02}"), &format!("2026-01-01T00:00:{i:02}.000Z"), i % 7 == 0);
        if i % 5 == 0 { m.body_text = None; }
        if i % 11 == 0 { m.body_text = Some("needle in a haystack".into()); }
        repo::insert_message(s.conn(), &m).unwrap();
    }
    assert!(repo::apply_delete(s.conn(), "c1", "m22", "u1").unwrap());
    let pred = |t: &str| t.contains("needle") || t.contains('3');
    for limit in [0usize, 1, 5, 200] {
        let old: Vec<String> = repo::messages_before(s.conn(), "c1", None, u32::MAX).unwrap().into_iter().rev()
            .filter(|m| !m.placeholder && m.body_text.as_deref().is_some_and(pred)).take(limit).map(|m| m.id).collect();
        let new: Vec<String> = repo::search_newest_first(s.conn(), "c1", limit, &pred).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(new, old, "limit {limit}");
        if limit == 200 { assert!(old.len() > 5, "the fixture must actually match several rows"); }
    }
}

/// `cargo test -p cl-store --test store search_timing -- --include-ignored --nocapture`: old (load all, filter) vs streamed, 50k rows, 2 KB content each.
#[test]
#[ignore = "timing"]
fn search_timing() {
    let mut s = Store::open_in_memory(&[1; 32]).unwrap();
    repo::ensure_conversation(s.conn(), "c1", "2026-01-01T00:00:00.000Z").unwrap();
    s.tx(|c| {
        for i in 0..50_000u32 {
            let mut m = msg(&format!("m{i:06}"), &format!("2026-01-01T{:02}:{:02}:{:02}.{:03}Z", i / 3_600_000 % 24, i / 60_000 % 60, i / 1000 % 60, i % 1000), false);
            m.content_json = format!(r#"{{"type":"text","text":"{}"}}"#, "y".repeat(2000));
            m.body_text = Some(if i % 100 == 0 { format!("common word {i}") } else { format!("filler {i}") });
            repo::insert_message(c, &m)?;
        }
        Ok(())
    }).unwrap();
    for (label, q) in [("common (500 hits, early stop at 200)", "common"), ("rare (0 hits, full scan)", "zzzz")] {
        let pred = |t: &str| t.to_lowercase().contains(q);
        let t = std::time::Instant::now();
        let old: Vec<String> = repo::messages_before(s.conn(), "c1", None, u32::MAX).unwrap().into_iter().rev()
            .filter(|m| !m.placeholder && m.body_text.as_deref().is_some_and(pred)).take(200).map(|m| m.id).collect();
        let t_old = t.elapsed();
        let t = std::time::Instant::now();
        let new: Vec<String> = repo::search_newest_first(s.conn(), "c1", 200, &pred).unwrap().into_iter().map(|m| m.id).collect();
        let t_new = t.elapsed();
        assert_eq!(old, new);
        println!("{label}: old {t_old:?}  new {t_new:?}  ({} hits)", new.len());
    }
}

#[test]
fn conversation_by_id_equals_finding_it_in_the_list() {
    let s = Store::open_in_memory(&[1; 32]).unwrap();
    for (i, id) in ["a", "b", "c"].iter().enumerate() {
        repo::upsert_conversation(s.conn(), &repo::Conversation { id: (*id).into(), kind: if i == 1 { "group" } else { "dm" }.into(), title: (i == 1).then(|| "Crew".to_string()), other_user_id: (i != 1).then(|| format!("u{i}")), created_at: format!("2026-01-0{}T00:00:00.000Z", i + 1), last_order_at: None, hidden_at: (i == 2).then(|| "2026-02-01T00:00:00.000Z".to_string()) }).unwrap();
    }
    for id in ["a", "b", "c", "missing"] {
        let by_list = repo::conversations(s.conn()).unwrap().into_iter().find(|v| v.id == id);
        let by_id = repo::conversation(s.conn(), id).unwrap();
        assert_eq!(by_id.as_ref().map(|c| (&c.id, &c.kind, &c.title, &c.other_user_id, &c.created_at, &c.last_order_at, &c.hidden_at)),
                   by_list.as_ref().map(|c| (&c.id, &c.kind, &c.title, &c.other_user_id, &c.created_at, &c.last_order_at, &c.hidden_at)), "{id}");
    }
    assert!(repo::conversation(s.conn(), "missing").unwrap().is_none());
}
