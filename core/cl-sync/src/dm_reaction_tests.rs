//! Owner rule (2026-11-21): in a 1:1 DM the OTHER person adding a reaction is unread +1 and one banner line; nowhere else, never for
//! anything but a live add. Every rule of the spec, positive and negative, through the same store / engine paths the pipeline uses.
use std::sync::Arc;

use cl_store::repo;

use crate::engine::{keys as k, Engine, EngineConfig};
use crate::server_ext::NotifMode;

const AGO_READ: i64 = 30_000;

fn engine() -> Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: None,
        db_key: [7; 32],
        api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(),
            platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "test".into(),
        media_dir: None,
    }).unwrap();
    e.with_store(|s| {
        repo::meta_set(s.conn(), k::USER_ID, "me").unwrap();
        repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap();
    });
    e
}

fn iso(ago_ms: i64) -> String { cl_crypto::time::to_iso(cl_net::api::now_ms() - ago_ms) }

/// A conversation of `kind` with one message of mine ("mine") and one of theirs ("theirs"), both read (the read marker is 30 s ago).
fn chat(kind: &str) -> Arc<Engine> {
    let e = engine();
    e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: kind.into(), title: Some("Sage".into()), other_user_id: Some("u2".into()),
        created_at: iso(3_600_000), last_order_at: None, hidden_at: None })).unwrap();
    put(&e, "mine", "me", "hello there", 60_000);
    put(&e, "theirs", "u2", "how are you", 50_000);
    e.apply_read_cursor("dm1", &iso(AGO_READ));
    e
}

fn put(e: &Engine, id: &str, author: &str, text: &str, ago: i64) {
    let at = iso(ago);
    e.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
        id: id.into(), conversation_id: "dm1".into(), author_user_id: Some(author.into()), author_device_id: Some("d".into()),
        kind: "text".into(), content_json: "{}".into(), body_text: Some(text.into()), sent_at: at.clone(), order_at: at,
        status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
    }).unwrap());
}

/// `author` adds / removes `emoji` on `target`, arriving `ago` ms ago on the server's clock.
fn react(e: &Engine, author: &str, target: &str, emoji: &str, add: bool, ago: i64) {
    let at = iso(ago);
    e.with_store(|s| crate::dm_reaction::apply(s.conn(), "me", "dm1", author, target, emoji, add, &at, cl_net::api::now_ms())).unwrap();
}

fn dm(e: &Engine) -> Vec<crate::push::PendingNotification> { e.take_notifications().into_iter().filter(|n| n.conversation_id == "dm1").collect() }
fn last_order(e: &Engine) -> Option<String> { e.with_read(|s| repo::conversations(s.conn())).unwrap().into_iter().find(|c| c.id == "dm1").unwrap().last_order_at }

#[test]
fn the_other_persons_add_on_my_message_is_unread_plus_one_and_one_banner() {
    let e = chat("dm");
    assert_eq!(e.unread_count("dm1"), 0);
    let order_before = last_order(&e);
    react(&e, "u2", "mine", "👍", true, 1_000);
    assert_eq!(e.unread_count("dm1"), 1, "unread exactly as if one new message had arrived");
    assert!(last_order(&e) > order_before, "the chat moves up the list like a new message");
    assert_eq!(e.app_badge_count(), 1, "feeds the app-icon badge");
    assert!(e.still_unread("dm1"));
    let n = dm(&e);
    assert_eq!(n.len(), 1);
    let n = &n[0];
    assert_eq!((n.title.as_str(), n.count, n.reaction_only, n.is_group, n.is_mention), ("Sage", 1, true, false, false));
    assert_eq!(n.body, "Reacted 👍 to: \u{201c}hello there\u{201d}");
    assert_eq!(n.sender_user_id.as_deref(), Some("u2"), "the sender's picture is the icon");
    assert_eq!(n.badge, 1);
    assert_eq!(n.lines.len(), 1);
    assert_eq!((n.lines[0].author_user_id.as_deref(), n.lines[0].message_id.as_str(), n.lines[0].media.as_deref()), (Some("u2"), "mine", None), "a tap jumps to the reacted-to message");
    // A message row it is not: the thread never sees it.
    let rows = e.with_read(|s| repo::messages_before(s.conn(), "dm1", None, 50)).unwrap();
    assert_eq!(rows.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["mine", "theirs"]);
    // Announced once.
    assert!(dm(&e).is_empty());
}

#[test]
fn a_reaction_on_their_own_message_alerts_too() {
    let e = chat("dm");
    react(&e, "u2", "theirs", "❤️", true, 500);
    assert_eq!(e.unread_count("dm1"), 1);
    assert_eq!(dm(&e)[0].body, "Reacted ❤️ to: \u{201c}how are you\u{201d}");
}

#[test]
fn nothing_alerts_in_a_group_a_channel_or_a_thread() {
    for kind in ["group", "channel", "thread", "unknown"] {
        let e = chat(kind);
        react(&e, "u2", "mine", "👍", true, 500);
        react(&e, "u3", "theirs", "🔥", true, 400);
        assert_eq!(e.unread_count("dm1"), 0, "{kind}: no unread");
        assert_eq!(e.app_badge_count(), 0, "{kind}: no app badge");
        assert!(dm(&e).is_empty(), "{kind}: no banner");
        assert!(e.with_read(|s| repo::notify_candidates(s.conn(), "me")).unwrap().is_empty(), "{kind}: not even a candidate");
        // The reaction itself is still applied to its message.
        assert_eq!(e.with_read(|s| repo::reactions(s.conn(), "mine")).unwrap().len(), 1, "{kind}: the pill still shows");
    }
}

#[test]
fn removing_a_reaction_changes_nothing() {
    let e = chat("dm");
    react(&e, "u2", "mine", "👍", true, 45_000); // arrived BEFORE the read marker: not news, so nothing alerted
    assert_eq!(e.unread_count("dm1"), 0);
    react(&e, "u2", "mine", "👍", false, 500);
    assert_eq!(e.unread_count("dm1"), 0, "a remove alone never alerts");
    assert!(dm(&e).is_empty());
    assert!(e.with_read(|s| repo::reactions(s.conn(), "mine")).unwrap().is_empty(), "the pill is gone");
    // Removing one that DID alert does not un-ring it and does not alert again.
    react(&e, "u2", "mine", "🔥", true, 400);
    assert_eq!(e.unread_count("dm1"), 1);
    react(&e, "u2", "mine", "🔥", false, 300);
    assert_eq!(e.unread_count("dm1"), 1, "unread follows the read marker, not the pill");
    assert_eq!(dm(&e).len(), 1, "one banner for the add, none for the remove");
    assert!(dm(&e).is_empty());
}

#[test]
fn my_own_reactions_from_any_of_my_devices_never_alert() {
    let e = chat("dm");
    react(&e, "me", "theirs", "👍", true, 500);
    react(&e, "me", "mine", "😂", true, 400);
    assert_eq!(e.unread_count("dm1"), 0);
    assert!(dm(&e).is_empty());
    assert_eq!(e.app_badge_count(), 0);
}

#[test]
fn history_backfill_and_first_load_never_alert() {
    // Not newer than the conversation's last-read point.
    let e = chat("dm");
    react(&e, "u2", "mine", "👍", true, 45_000);
    let read_at = e.with_read(|s| repo::conversation_type_and_read_at(s.conn(), "dm1")).unwrap().unwrap().1;
    e.with_store(|s| crate::dm_reaction::apply(s.conn(), "me", "dm1", "u2", "theirs", "🔥", true, &read_at, cl_net::api::now_ms())).unwrap();
    assert_eq!(e.unread_count("dm1"), 0, "older than / exactly at the read point");
    assert!(dm(&e).is_empty());
    // A conversation with no read marker yet (first load): only a fresh arrival is live, a backlog is not.
    let e = engine();
    e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()),
        created_at: iso(86_400_000), last_order_at: None, hidden_at: None })).unwrap();
    put(&e, "mine", "me", "hello there", 3_600_000);
    react(&e, "u2", "mine", "👍", true, 3_000_000);
    react(&e, "u2", "mine", "🔥", true, 600_000);
    assert_eq!(e.unread_count("dm1"), 0, "an hour-old backlog with no read marker is history");
    react(&e, "u2", "mine", "😂", true, 2_000);
    assert_eq!(e.unread_count("dm1"), 1, "a fresh arrival is live");
}

#[test]
fn a_duplicate_of_the_same_reactor_message_emoji_alerts_once_ever() {
    let e = chat("dm");
    react(&e, "u2", "mine", "👍", true, 3_000);
    react(&e, "u2", "mine", "👍", true, 2_000); // replayed add
    assert_eq!(e.unread_count("dm1"), 1);
    react(&e, "u2", "mine", "👍", false, 1_500);
    react(&e, "u2", "mine", "👍", true, 1_000); // add / remove / add
    assert_eq!(e.unread_count("dm1"), 1, "the same (message, emoji) never alerts twice");
    assert_eq!(dm(&e).len(), 1);
    react(&e, "u2", "mine", "👍", true, 500);
    assert!(dm(&e).is_empty());
}

#[test]
fn rapid_reactions_are_separate_lines_each_counting_once() {
    let e = chat("dm");
    react(&e, "u2", "mine", "👍", true, 3_000);
    react(&e, "u2", "mine", "🔥", true, 2_000);
    react(&e, "u2", "theirs", "👍", true, 1_000);
    assert_eq!(e.unread_count("dm1"), 3, "+1 per alerting reaction event");
    let n = dm(&e);
    assert_eq!(n.len(), 1, "one conversation notification");
    assert_eq!((n[0].count, n[0].lines.len()), (3, 3));
    assert_eq!(n[0].lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["Reacted 👍 to: \u{201c}hello there\u{201d}", "Reacted 🔥 to: \u{201c}hello there\u{201d}", "Reacted 👍 to: \u{201c}how are you\u{201d}"]);
    // The next reaction rings again with only itself NEW; the stack keeps the unread ones.
    react(&e, "u2", "theirs", "😮", true, 100);
    let n = dm(&e);
    assert_eq!((n[0].count, n[0].lines.len()), (1, 4));
}

#[test]
fn a_muted_chat_counts_unread_like_a_muted_message_but_never_rings() {
    for mode in [NotifMode::None, NotifMode::Mentions] {
        let e = chat("dm");
        e.set_chat_notif_mode("dm1", mode).unwrap();
        // The same chat, a muted MESSAGE, for comparison.
        put(&e, "muted-msg", "u2", "hi", 5_000);
        react(&e, "u2", "mine", "👍", true, 1_000);
        assert_eq!(e.unread_count("dm1"), 2, "{mode:?}: the message and the reaction both count");
        assert!(dm(&e).is_empty(), "{mode:?}: nothing rings");
        // Unmuting later does not ring for what arrived while muted.
        e.set_chat_notif_mode("dm1", NotifMode::All).unwrap();
        assert!(dm(&e).is_empty());
        react(&e, "u2", "theirs", "🔥", true, 100);
        assert_eq!(dm(&e).len(), 1, "a new reaction after unmuting rings");
    }
}

#[test]
fn opening_the_chat_mark_as_read_and_another_devices_read_clear_it_like_a_message() {
    // Opening the DM / Mark as Read: the existing read path.
    let e = chat("dm");
    react(&e, "u2", "mine", "👍", true, 1_000);
    assert_eq!((e.unread_count("dm1"), e.app_badge_count()), (1, 1));
    e.mark_read("dm1").unwrap();
    assert_eq!((e.unread_count("dm1"), e.app_badge_count()), (0, 0));
    assert!(!e.still_unread("dm1"), "the banner goes");
    assert!(dm(&e).is_empty());
    // Read on another device: the synced cursor (the server's read time, after the reaction arrived).
    let e = chat("dm");
    react(&e, "u2", "mine", "👍", true, 1_000);
    e.apply_read_cursor("dm1", &iso(0));
    assert_eq!(e.unread_count("dm1"), 0);
    assert!(dm(&e).is_empty(), "a late wake builds nothing for what the other device read");
    // And the next reaction alerts again.
    react(&e, "u2", "theirs", "🔥", true, -100);
    assert_eq!(e.unread_count("dm1"), 1);
}

#[test]
fn messages_and_reactions_share_one_unread_count_and_one_stack() {
    let e = chat("dm");
    put(&e, "new1", "u2", "ping", 3_000);
    react(&e, "u2", "mine", "👍", true, 2_000);
    put(&e, "new2", "u2", "pong", 1_000);
    assert_eq!(e.unread_count("dm1"), 3);
    let n = dm(&e);
    assert_eq!((n[0].count, n[0].reaction_only), (3, false));
    assert_eq!(n[0].lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["ping", "Reacted 👍 to: \u{201c}hello there\u{201d}", "pong"], "in arrival order");
    assert_eq!(n[0].body, "pong");
    e.mark_read("dm1").unwrap();
    assert_eq!(e.unread_count("dm1"), 0);
}

#[test]
fn the_body_uses_the_message_preview_words_and_names_custom_emoji() {
    let e = chat("dm");
    e.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
        id: "pic".into(), conversation_id: "dm1".into(), author_user_id: Some("me".into()), author_device_id: None, kind: "attachment".into(),
        content_json: r#"{"filename":"a.png","mime":"image/png"}"#.into(), body_text: None, sent_at: iso(20_000), order_at: iso(20_000), status: "sent".into(),
        edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None }).unwrap());
    react(&e, "u2", "pic", "<:party_blob:42>", true, 1_000);
    assert_eq!(dm(&e)[0].body, "Reacted :party_blob: to: \u{201c}Photo\u{201d}");
    // A long message is cut like a message preview.
    let long = "word ".repeat(100);
    put(&e, "long", "me", &long, 900);
    react(&e, "u2", "long", "👍", true, 800);
    let body = dm(&e)[0].body.clone();
    assert!(body.starts_with("Reacted 👍 to: \u{201c}word word") && body.ends_with("\u{2026}\u{201d}") && body.chars().count() < 280, "{body}");
    // The reacted-to message deleted before the banner: no quote.
    put(&e, "gone", "me", "secret", 700);
    react(&e, "u2", "gone", "👍", true, 600);
    e.with_store(|s| s.conn().execute("UPDATE messages SET deleted = 1 WHERE id = 'gone'", [])).unwrap();
    assert_eq!(dm(&e)[0].body, "Reacted 👍 to a message");
}

#[test]
fn a_reaction_on_a_message_of_another_conversation_or_a_deleted_one_is_ignored() {
    let e = chat("dm");
    e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm2".into(), kind: "dm".into(), title: None, other_user_id: Some("u3".into()), created_at: iso(3_600_000), last_order_at: None, hidden_at: None })).unwrap();
    let at = iso(500);
    e.with_store(|s| crate::dm_reaction::apply(s.conn(), "me", "dm2", "u3", "mine", "👍", true, &at, cl_net::api::now_ms())).unwrap();
    assert_eq!(e.unread_count("dm2"), 0);
    assert!(e.with_read(|s| repo::reactions(s.conn(), "mine")).unwrap().is_empty(), "never lands on another chat's message");
    e.with_store(|s| s.conn().execute("UPDATE messages SET deleted = 1 WHERE id = 'theirs'", [])).unwrap();
    react(&e, "u2", "theirs", "👍", true, 400);
    assert_eq!(e.unread_count("dm1"), 0);
}

#[test]
fn clearing_a_chats_history_drops_its_alerts() {
    let e = chat("dm");
    react(&e, "u2", "mine", "👍", true, 500);
    e.with_store(|s| repo::clear_history(s.conn(), "dm1")).unwrap();
    assert_eq!(e.with_read(|s| repo::reaction_alert_count(s.conn(), "dm1", "me")).unwrap(), 0);
}

