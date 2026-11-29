//! Query-plan guard (speed-pass): the hot list / thread / unread queries must use an index, never a full scan of `messages`.
//! `cargo test -p cl-store --test explain_plans -- --nocapture` prints every plan.
use cl_store::Store;
use zeroize::Zeroizing;

fn plan(c: &rusqlite::Connection, sql: &str) -> String {
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let rows: Vec<String> = st.query_map([], |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect();
    rows.join(" | ")
}

#[test]
fn hot_queries_use_indexes() {
    let store = Store::open_in_memory(&Zeroizing::new([7u8; 32])).unwrap();
    let c = store.conn();
    let q: &[(&str, &str, bool)] = &[
        ("thread page", "SELECT * FROM (SELECT * FROM messages WHERE conversation_id = 'c' AND deleted = 0 AND ('x' IS NULL OR order_at < 'x') ORDER BY order_at DESC, id DESC LIMIT 50) ORDER BY order_at ASC, id ASC", true),
        ("unread count", "SELECT COUNT(*) FROM messages m JOIN conversations v ON v.id = m.conversation_id WHERE m.conversation_id = 'c' AND m.deleted = 0 AND m.placeholder = 0 AND COALESCE(m.author_user_id,'') <> 'me' AND m.order_at > COALESCE(v.read_at,'')", true),
        ("by id", "SELECT * FROM messages WHERE id = 'a' AND conversation_id = 'c' LIMIT 1", true),
        ("by server id", "SELECT * FROM messages WHERE server_id = 'a' AND conversation_id = 'c' LIMIT 1", true),
        ("reactions of a message", "SELECT * FROM reactions WHERE message_id = 'm'", true),
        ("media of a message", "SELECT * FROM media WHERE message_id = 'm'", true),
        ("last_order_at list", "SELECT id FROM conversations ORDER BY COALESCE(last_order_at, created_at) DESC", false),
    ];
    for (name, sql, must_index) in q {
        let p = plan(c, sql);
        println!("{name}: {p}");
        if *must_index { assert!(!p.contains("SCAN messages") && !p.contains("SCAN reactions") && !p.contains("SCAN media"), "{name} scans: {p}"); }
    }
}

/// `own_author::unattributed_conversations` + `attribute` run under the store write lock on every device listing / own-identity fetch.
/// They look for author-less rows from the account's own devices, which are rare: the plan must be the partial index, not a scan of all
/// messages. `cargo test -p cl-store --test explain_plans unattributed -- --nocapture --include-ignored` also prints the timing over 200k rows.
const UNATTRIBUTED: &str = "SELECT DISTINCT conversation_id FROM messages WHERE (author_user_id IS NULL OR author_user_id = '') AND placeholder = 0 AND author_device_id IS NOT NULL";
const ATTRIBUTE: &str = "UPDATE messages SET author_user_id = 'me' WHERE (author_user_id IS NULL OR author_user_id = '') AND placeholder = 0 AND author_device_id IN ('d1','d2')";

#[test]
fn unattributed_lookup_uses_the_partial_index() {
    let store = Store::open_in_memory(&Zeroizing::new([7u8; 32])).unwrap();
    let c = store.conn();
    for (name, sql) in [("unattributed conversations", UNATTRIBUTED), ("attribute", ATTRIBUTE)] {
        let p = plan(c, sql);
        println!("{name}: {p}");
        assert!(p.contains("messages_unattributed"), "{name} does not use the partial index: {p}");
    }
}

#[test]
#[ignore = "timing, 200k rows"]
fn unattributed_lookup_timing() {
    let store = Store::open_in_memory(&Zeroizing::new([7u8; 32])).unwrap();
    let c = store.conn();
    c.execute_batch("BEGIN").unwrap();
    {
        let mut ins = c.prepare("INSERT INTO messages (id, conversation_id, author_user_id, author_device_id, kind, content_json, body_text, sent_at, order_at, status) VALUES (?1, ?2, 'u', 'd', 'text', ?3, 'hello', '2026-01-01', ?4, 'received')").unwrap();
        let blob = "x".repeat(300);
        for i in 0..200_000u32 { ins.execute(rusqlite::params![format!("m{i}"), format!("c{}", i % 40), blob, format!("2026-01-01T00:{:08}", i)]).unwrap(); }
    }
    c.execute_batch("COMMIT").unwrap();
    let t = std::time::Instant::now();
    let mut n = 0;
    for _ in 0..20 {
        let mut st = c.prepare(UNATTRIBUTED).unwrap();
        n += st.query_map([], |r| r.get::<_, String>(0)).unwrap().count();
    }
    println!("unattributed_conversations x20 over 200k rows: {:?} ({} rows)", t.elapsed(), n);
}

/// speed lane: the set-based Messages-list statements (`repo::last_messages_all`, `list_counts_all`, `unread_texts_all`) are the per-chat ones
/// driven from `conversations`; each per-chat probe must stay an index range, never a scan of `messages`. No index was added.
#[test]
fn chat_list_batch_queries_use_indexes() {
    let store = Store::open_in_memory(&Zeroizing::new([7u8; 32])).unwrap();
    let c = store.conn();
    let q: &[(&str, &str)] = &[
        ("last messages, all chats", "SELECT m.id FROM conversations v CROSS JOIN messages m ON m.id = (SELECT id FROM messages WHERE conversation_id = v.id AND deleted = 0 ORDER BY order_at DESC, id DESC LIMIT 1)"),
        ("unread counts, all chats", "SELECT v.id, (SELECT COUNT(*) FROM messages m WHERE m.conversation_id = v.id AND m.deleted = 0 AND m.placeholder = 0 AND m.kind <> 'call_key' AND COALESCE(m.author_user_id, '') <> 'me' AND m.order_at > COALESCE(v.read_at, '')), (SELECT COUNT(*) FROM reaction_alerts a WHERE a.conversation_id = v.id AND a.reactor_user_id <> 'me' AND a.order_at > COALESCE(v.read_at, '')) FROM conversations v"),
        ("unread texts, all chats", "SELECT v.id, m.body_text FROM conversations v CROSS JOIN messages m ON m.conversation_id = v.id WHERE m.deleted = 0 AND m.placeholder = 0 AND m.kind = 'text' AND m.body_text IS NOT NULL AND COALESCE(m.author_user_id, '') <> 'me' AND m.order_at > COALESCE(v.read_at, '')"),
        ("meta by prefix", "SELECT key, value FROM meta WHERE key >= 'key_warn:' AND key < 'key_warn;'"),
    ];
    for (name, sql) in q {
        let p = plan(c, sql);
        println!("{name}: {p}");
        assert!(!p.contains("SCAN m ") && !p.contains("SCAN m|") && !p.ends_with("SCAN m") && !p.contains("SCAN messages") && !p.contains("SCAN a") && !p.contains("SCAN meta"), "{name} scans: {p}");
    }
}
