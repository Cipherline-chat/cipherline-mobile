//! speed lane: `conversations()` (set-based, all chats at once) against `conversations_reference()` (the pre-speed-lane read: one
//! `conversation_row` of per-chat statements per chat). Every field of every row must be equal, in the same order, for every case the list
//! can show. `cargo test -p cl-ffi chat_list_parity`.
use super::*;
use std::path::PathBuf;

fn dir(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("cl-chatlist-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(tag: &str) -> (Arc<ClEngine>, PathBuf) {
    let d = dir(tag);
    let e = ClEngine::open(EngineSettings {
        db_path: d.join("core.db").to_string_lossy().into(), db_key: vec![7u8; 32],
        api_base_url: "http://127.0.0.1:9/v1".into(), ws_url: "ws://127.0.0.1:9/v1/ws".into(), app_version: "0.0.0".into(), platform: "test".into(),
        device_name: "test".into(), attest_secret: None, extra_roots_pem: None, media_dir: d.join("media").to_string_lossy().into(), resolve_overrides: vec![],
    }).unwrap();
    (e, d)
}

/// Minute `i` of a fixed day (millisecond part varies so ordering is exercised).
fn t(i: usize) -> String { format!("2026-03-01T{:02}:{:02}:00.{:03}Z", 6 + (i / 60) % 16, i % 60, 0) }

#[derive(Clone)]
struct M { id: String, conv: String, author: Option<&'static str>, device: Option<&'static str>, kind: &'static str, body: Option<String>, content: String,
    at: usize, status: &'static str, deleted: bool, placeholder: bool }

fn put(c: &cl_store::rusqlite::Connection, m: &M) {
    repo::insert_message(c, &repo::Message {
        id: m.id.clone(), conversation_id: m.conv.clone(), author_user_id: m.author.map(str::to_owned), author_device_id: m.device.map(str::to_owned),
        kind: m.kind.into(), content_json: m.content.clone(), body_text: m.body.clone(), sent_at: t(m.at), order_at: t(m.at), status: m.status.into(),
        edited_at: None, deleted: m.deleted, placeholder: m.placeholder, saved: false, reply_to_id: None,
    }).unwrap();
}

fn mk(conv: &str, n: usize, at: usize, author: Option<&'static str>, kind: &'static str, body: Option<&str>) -> M {
    M { id: format!("{conv}-{n}"), conv: conv.into(), author, device: None, kind, body: body.map(str::to_owned), content: "{\"type\":\"text\"}".into(), at,
        status: if author == Some("me") { "sent" } else { "received" }, deleted: false, placeholder: false }
}

fn conv(c: &cl_store::rusqlite::Connection, id: &str, kind: &str, title: Option<&str>, other: Option<&str>, hidden_at: Option<String>) {
    repo::upsert_conversation(c, &repo::Conversation { id: id.into(), kind: kind.into(), title: title.map(str::to_owned), other_user_id: other.map(str::to_owned), created_at: t(0), last_order_at: None, hidden_at: None }).unwrap();
    // (upsert never writes hidden_at: closing a chat is its own statement)
    if hidden_at.is_some() { repo::set_hidden(c, id, hidden_at.as_deref()).unwrap(); }
}

fn set_read(c: &cl_store::rusqlite::Connection, id: &str, at: Option<String>) {
    c.execute("UPDATE conversations SET read_at = ?2 WHERE id = ?1", cl_store::rusqlite::params![id, at]).unwrap();
}

fn assert_parity(e: &ClEngine, what: &str) -> usize {
    let fast = e.conversations();
    let slow = e.conversations_reference();
    assert_eq!(fast.len(), slow.len(), "{what}: row count");
    for (f, s) in fast.iter().zip(slow.iter()) { assert_eq!(f, s, "{what}: row {}", s.id); }
    assert_eq!(fast, slow, "{what}");
    // and the single-chat read agrees with its row of the list
    for s in &slow { assert_eq!(e.conversation(s.id.clone()).as_ref(), Some(s), "{what}: conversation({})", s.id); }
    fast.len()
}

/// Every case the list can show, in one store.
fn curated(e: &ClEngine) {
    let _g = e.rt.enter();
    e.engine.with_store(|s| {
        let c = s.conn();
        repo::meta_set(c, "user_id", "me").unwrap();
        for (id, un, dn) in [("me", "meuser", "Me Myself"), ("u1", "ann", "Ann"), ("u2", "bob", "Bob"), ("u3", "cat", "Cat"), ("u4", "dan", ""), ("u5", "eve", "Eve")] {
            repo::upsert_user(c, id, Some(un), Some(dn)).unwrap();
        }
        c.execute("UPDATE users SET display_name = NULL WHERE id = 'u4'", []).unwrap(); // name falls back to the username
        let me_ping = "hello <@u:me:Me> there";
        c.execute_batch("BEGIN").unwrap();
        // 1. never opened (read_at NULL): everything from others is unread
        conv(c, "never", "dm", None, Some("u1"), None);
        for i in 1..=4 { put(c, &mk("never", i, 10 + i, Some("u1"), "text", Some("hi"))); }
        // 2. read up to a middle message
        conv(c, "middle", "dm", None, Some("u2"), None);
        for i in 1..=6 { put(c, &mk("middle", i, 20 + i, if i % 2 == 0 { Some("me") } else { Some("u2") }, "text", Some("x"))); }
        set_read(c, "middle", Some(t(23)));
        // 3. everything read
        conv(c, "allread", "dm", None, Some("u3"), None);
        for i in 1..=3 { put(c, &mk("allread", i, 30 + i, Some("u3"), "text", Some("y"))); }
        set_read(c, "allread", Some(t(33)));
        // 4. only my own messages (+ an author-less row from one of my devices, + one from a stranger device)
        conv(c, "own", "dm", None, Some("u1"), None);
        put(c, &mk("own", 1, 40, Some("me"), "text", Some("mine")));
        let mut devrow = mk("own", 2, 41, None, "text", Some("from my other phone")); devrow.device = Some("dev-mine"); devrow.status = "sent";
        put(c, &devrow);
        let mut stranger = mk("own", 3, 42, None, "text", Some("from nowhere")); stranger.device = Some("dev-stranger");
        put(c, &stranger);
        cl_sync::own_author::remember(c, &["dev-mine".to_owned()]);
        // 5. last message is an author-less own-device row (preview "You: ...")
        conv(c, "ownlast", "dm", None, Some("u2"), None);
        put(c, &mk("ownlast", 1, 50, Some("u2"), "text", Some("q")));
        let mut dl = mk("ownlast", 2, 51, None, "text", Some("answer from my tablet")); dl.device = Some("dev-mine");
        put(c, &dl);
        // 6. deleted last message -> the previous one shows; deleted rows are not unread
        conv(c, "deleted", "dm", None, Some("u3"), None);
        put(c, &mk("deleted", 1, 60, Some("u3"), "text", Some("kept")));
        let mut d = mk("deleted", 2, 61, Some("u3"), "text", Some("gone")); d.deleted = true; put(c, &d);
        // 7. placeholders: not unread, but they can be the last visible row
        conv(c, "placeholder", "dm", None, Some("u1"), None);
        put(c, &mk("placeholder", 1, 70, Some("u1"), "text", Some("real")));
        let mut p = mk("placeholder", 2, 71, Some("u1"), "text", None); p.placeholder = true; put(c, &p);
        // 8. reaction alerts (DM): unread ones count, own / already-read ones do not; reactions themselves never do
        conv(c, "alerts", "dm", None, Some("u2"), None);
        put(c, &mk("alerts", 1, 80, Some("me"), "text", Some("react to me")));
        put(c, &mk("alerts", 2, 81, Some("u2"), "text", Some("seen")));
        set_read(c, "alerts", Some(t(81)));
        for (who, tgt, emo, at) in [("u2", "alerts-1", "👍", 82), ("u2", "alerts-1", "❤", 83), ("me", "alerts-1", "😀", 84), ("u2", "alerts-1", "🎉", 70)] {
            repo::add_reaction_alert(c, &repo::ReactionAlert { conversation_id: "alerts".into(), reactor_user_id: who.into(), target_id: tgt.into(), emoji: emo.into(), order_at: t(at) }).unwrap();
        }
        repo::add_reaction_alert(c, &repo::ReactionAlert { conversation_id: "never".into(), reactor_user_id: "u1".into(), target_id: "never-1".into(), emoji: "👍".into(), order_at: t(99) }).unwrap();
        // a plain reaction row on a message: not unread
        c.execute("INSERT INTO reactions (message_id, user_id, emoji) VALUES ('allread-1', 'u3', '👍')", []).unwrap();
        // 9. edits / system rows / call rows / non-text kinds
        conv(c, "kinds", "group", Some("Kinds"), None, None);
        put(c, &mk("kinds", 1, 90, Some("u1"), "text", Some("edited text")));
        c.execute("UPDATE messages SET edited_at = ?1 WHERE id = 'kinds-1'", [t(91)]).unwrap();
        put(c, &mk("kinds", 2, 92, Some("u3"), "system", None));
        let mut ck = mk("kinds", 3, 93, Some("u2"), "call_key", None); ck.content = "{\"call_id\":\"c1\"}".into(); put(c, &ck);
        let mut at = mk("kinds", 4, 94, Some("u2"), "attachment", None); at.content = "{\"type\":\"attachment\",\"filename\":\"a.png\",\"mime\":\"image/png\"}".into(); put(c, &at);
        let mut st = mk("kinds", 5, 95, Some("u3"), "text", Some("Sticker fallback")); st.content = "{\"type\":\"text\",\"sticker\":{\"id\":\"wave\",\"name\":\"wave\"}}".into(); put(c, &st);
        // 10. a call row is the last message
        conv(c, "calllast", "dm", None, Some("u4"), None);
        put(c, &mk("calllast", 1, 100, Some("u4"), "text", Some("ring ring")));
        let mut ck2 = mk("calllast", 2, 101, Some("u4"), "call_key", None); ck2.content = "{\"call_id\":\"c2\"}".into(); put(c, &ck2);
        // 11. mentions: me / @everyone / @here / a keyword / someone else / mention of me from myself
        conv(c, "mentions", "group", Some("Pings"), None, None);
        put(c, &mk("mentions", 1, 110, Some("u1"), "text", Some(me_ping)));
        put(c, &mk("mentions", 2, 111, Some("u2"), "text", Some("hey @everyone")));
        put(c, &mk("mentions", 3, 112, Some("u3"), "text", Some("psst @here now")));
        put(c, &mk("mentions", 4, 113, Some("u1"), "text", Some("the Deploy is today")));
        put(c, &mk("mentions", 5, 114, Some("u2"), "text", Some("ping <@u:u3:Cat> only")));
        put(c, &mk("mentions", 6, 115, Some("me"), "text", Some("I said @everyone and <@u:me:Me>")));
        put(c, &mk("mentions", 7, 116, Some("u1"), "text", Some("redeploying lunchbox")));
        let mut dm = mk("mentions", 8, 117, Some("u1"), "text", Some("@everyone but deleted")); dm.deleted = true; put(c, &dm);
        let mut pm = mk("mentions", 9, 118, Some("u1"), "text", Some("@everyone but placeholder")); pm.placeholder = true; put(c, &pm);
        // 12. notification modes: saved Mentions, a live mute (also unread + pinged), and the old saved None
        conv(c, "modemention", "dm", None, Some("u5"), None);
        put(c, &mk("modemention", 1, 120, Some("u5"), "text", Some("@here hi")));
        conv(c, "muted", "dm", None, Some("u1"), None);
        put(c, &mk("muted", 1, 121, Some("u1"), "text", Some(me_ping)));
        conv(c, "mutedmode", "group", Some("Muted + Mentions"), None, None);
        put(c, &mk("mutedmode", 1, 122, Some("u2"), "text", Some("hi")));
        // 13. blocked / warned contacts
        conv(c, "warned", "dm", None, Some("u3"), None);
        put(c, &mk("warned", 1, 123, Some("u3"), "text", Some("new key")));
        conv(c, "idwarned", "dm", None, Some("u2"), None);
        put(c, &mk("idwarned", 1, 124, Some("u2"), "text", Some("identity")));
        // 14. zero messages (created_at is the activity), with and without a title / name
        conv(c, "empty", "dm", None, Some("u1"), None);
        conv(c, "emptygroup", "group", Some("Nobody here"), None, None);
        conv(c, "emptyunknown", "dm", None, Some("ghost"), None);
        conv(c, "emptytitled", "dm", Some("Pinned Title"), Some("u2"), None);
        // 15. hidden: still hidden (no newer message) and re-opened (newer message)
        conv(c, "hiddenstill", "dm", None, Some("u2"), Some(t(300)));
        put(c, &mk("hiddenstill", 1, 130, Some("u2"), "text", Some("old")));
        conv(c, "hiddenback", "dm", None, Some("u3"), Some(t(131)));
        put(c, &mk("hiddenback", 1, 130, Some("u3"), "text", Some("old")));
        put(c, &mk("hiddenback", 2, 140, Some("u3"), "text", Some("newer than the close")));
        // 16. self chat (title gets " (You)"), with and without a title
        conv(c, "self", "dm", None, Some("me"), None);
        put(c, &mk("self", 1, 150, Some("me"), "text", Some("note to self")));
        conv(c, "selftitled", "dm", Some("Notes (You)"), Some("me"), None);
        // 17. pending / failed own last message
        conv(c, "pending", "dm", None, Some("u1"), None);
        let mut pend = mk("pending", 1, 160, Some("me"), "text", Some("sending...")); pend.status = "pending"; put(c, &pend);
        conv(c, "failed", "dm", None, Some("u2"), None);
        let mut fail = mk("failed", 1, 161, Some("me"), "text", Some("could not send")); fail.status = "failed"; put(c, &fail);
        conv(c, "theirpending", "dm", None, Some("u2"), None);
        let mut tp = mk("theirpending", 1, 162, Some("u2"), "text", Some("odd")); tp.status = "pending"; put(c, &tp);
        // 18. ORDER TIES: same last time in three chats, and two messages with the same order_at in one chat (id breaks the tie)
        for k in 0..3 { conv(c, &format!("tie{k}"), "dm", None, Some("u5"), None); }
        put(c, &mk("tie0", 1, 170, Some("u5"), "text", Some("same time a")));
        put(c, &mk("tie1", 1, 170, Some("u5"), "text", Some("same time b")));
        put(c, &mk("tie2", 1, 170, Some("me"), "text", Some("same time c")));
        conv(c, "sameorder", "dm", None, Some("u1"), None);
        put(c, &mk("sameorder", 1, 171, Some("u1"), "text", Some("first id")));
        put(c, &mk("sameorder", 2, 171, Some("me"), "text", Some("second id wins")));
        // 19. a message from "me" with an empty author string / empty-string author_user_id
        conv(c, "emptyauthor", "dm", None, Some("u1"), None);
        let mut ea = mk("emptyauthor", 1, 180, Some(""), "text", Some("blank author")); ea.device = Some("dev-mine"); put(c, &ea);
        // 20. a very long chat all unread
        conv(c, "long", "dm", None, Some("u3"), None);
        for i in 1..=120 { put(c, &mk("long", i, 200 + i % 90, Some("u3"), "text", Some(if i % 40 == 0 { "@everyone" } else { "m" }))); }
        // 21. timestamps in a different shape than ours (clients format send times differently)
        conv(c, "odd-time", "dm", None, Some("u2"), None);
        let mut ot = mk("odd-time", 1, 190, Some("u2"), "text", Some("odd")); ot.at = 190; put(c, &ot);
        c.execute("UPDATE messages SET sent_at = '2026-03-01T09:10:00Z' WHERE id = 'odd-time-1'", []).unwrap();
        c.execute_batch("COMMIT").unwrap();
        repo::meta_set(c, "key_warn:u3", "1").unwrap();
        repo::meta_set(c, "identity_warn:u2", "{}").unwrap();
    });
    e.engine.set_chat_notif_mode("modemention", cl_sync::server_ext::NotifMode::Mentions).unwrap();
    e.engine.set_chat_notif_mode("muted", cl_sync::server_ext::NotifMode::None).unwrap();
    e.engine.set_chat_notif_mode("mutedmode", cl_sync::server_ext::NotifMode::Mentions).unwrap();
    e.engine.mute_set("mutedmode", cl_sync::timed_mute::MuteDuration::Forever).unwrap();
}

#[test]
fn chat_list_parity_curated_default_keywords() {
    let (e, d) = open("curated");
    curated(&e);
    let n = assert_parity(&e, "no keywords");
    assert!(n > 30, "the store really has the chats: {n}");
    // spot-check the cases whose meaning matters so the parity test is not vacuous
    let by = |id: &str| e.conversations().into_iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{id} missing"));
    assert_eq!(by("never").unread, 4 + 1, "never opened: all four texts + the unread reaction alert");
    assert_eq!(by("middle").unread, 1, "read up to a middle message: only message 5 is later and from the other side (4 and 6 are mine)");
    assert_eq!(by("allread").unread, 0);
    assert_eq!(by("alerts").unread, 2, "two unread alerts from someone else; mine and the already-read one do not count");
    assert_eq!(by("kinds").unread, 4, "edit text, system, attachment, sticker count; a call_key row does not");
    assert_eq!(by("mentions").mention_count, 3, "me + @everyone + @here; keyword off; my own and deleted/placeholder rows excluded");
    assert_eq!(by("muted").notif_mode, "none");
    assert_eq!(by("mutedmode").notif_mode, "none");
    assert_eq!(by("modemention").notif_mode, "mentions");
    assert!(by("warned").unverified && by("idwarned").unverified);
    assert!(by("self").is_self && by("self").title.as_deref() == Some("Me Myself (You)"));
    assert!(e.conversations().iter().all(|c| c.id != "hiddenstill"), "a closed chat stays hidden");
    assert!(e.conversations().iter().any(|c| c.id == "hiddenback"), "a newer message reopens it");
    assert_eq!(by("deleted").preview.as_deref().map(|p| p.contains("kept")), Some(true));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn chat_list_parity_curated_with_keywords() {
    let (e, d) = open("curated-kw");
    curated(&e);
    e.engine.set_setting("notif.keywords", Some("deploy\nlunch\n  \n")).unwrap();
    assert_parity(&e, "keywords");
    let by = |id: &str| e.conversations().into_iter().find(|c| c.id == id).unwrap();
    assert_eq!(by("mentions").mention_count, 4, "keyword 'deploy' (whole word) joins the pings; 'redeploying lunchbox' does not match");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn chat_list_parity_after_state_changes() {
    let (e, d) = open("changes");
    curated(&e);
    assert_parity(&e, "start");
    // read everything, reopen the hidden chat, unmute, clear a key warning, change keywords: each step stays equal
    e.engine.with_store(|s| { s.conn().execute_batch("UPDATE conversations SET read_at = '9999'").unwrap(); });
    assert_parity(&e, "all read");
    e.engine.with_store(|s| { s.conn().execute_batch("UPDATE conversations SET read_at = NULL, hidden_at = NULL").unwrap(); });
    assert_parity(&e, "nothing read, nothing hidden");
    e.engine.unmute("muted").unwrap();
    e.engine.set_chat_notif_mode("modemention", cl_sync::server_ext::NotifMode::All).unwrap();
    e.engine.with_store(|s| { s.conn().execute_batch("DELETE FROM meta WHERE key LIKE 'key_warn:%'").unwrap(); });
    e.engine.set_setting("notif.keywords", Some("m")).unwrap();
    assert_parity(&e, "after changes");
    e.engine.with_store(|s| { repo::delete_conversation(s.conn(), "long").unwrap(); });
    assert_parity(&e, "after deleting a chat");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn chat_list_parity_empty_and_signed_out() {
    let (e, d) = open("empty");
    assert_eq!(assert_parity(&e, "empty store"), 0);
    // no user id at all (signed out): same answers
    e.engine.with_store(|s| { conv(s.conn(), "x", "dm", None, Some("u1"), None); put(s.conn(), &mk("x", 1, 5, Some("u1"), "text", Some("hi"))); });
    assert_parity(&e, "no account");
    let _ = std::fs::remove_dir_all(d);
}

/// Tiny deterministic generator (no extra dependency).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); self.0 >> 33 }
    fn below(&mut self, n: usize) -> usize { (self.next() % n as u64) as usize }
    fn chance(&mut self, pct: usize) -> bool { self.below(100) < pct }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T { v[self.below(v.len())] }
}

#[test]
fn chat_list_parity_randomized() {
    const AUTHORS: [Option<&str>; 7] = [Some("me"), Some("u1"), Some("u2"), Some("u3"), Some(""), None, Some("ghost")];
    const KINDS: [&str; 7] = ["text", "text", "text", "attachment", "system", "call_key", "klipy_gif"];
    const BODIES: [&str; 9] = ["hi", "@everyone", "@here", "<@u:me:Me> look", "deploy it", "Deploy!", "nothing", "x <@u:u2:Bob>", "lunch?"];
    const STATUS: [&str; 3] = ["sent", "pending", "failed"];
    for seed in 0..40u64 {
        let mut r = Rng(seed * 7919 + 13);
        let (e, d) = open(&format!("rand{seed}"));
        let _g = e.rt.enter();
        let n_chats = 1 + r.below(14);
        let kw = r.chance(40);
        e.engine.with_store(|s| {
            let c = s.conn();
            repo::meta_set(c, "user_id", "me").unwrap();
            for (id, dn) in [("me", Some("Me")), ("u1", Some("Ann")), ("u2", None), ("u3", Some("Cat"))] { repo::upsert_user(c, id, Some(&format!("{id}name")), dn).unwrap(); }
            cl_sync::own_author::remember(c, &["dev-mine".to_owned()]);
            c.execute_batch("BEGIN").unwrap();
            for k in 0..n_chats {
                let id = format!("c{k}");
                let is_group = r.chance(30);
                let other = r.pick(&["u1", "u2", "u3", "me", "ghost"]);
                let title = r.chance(35).then(|| if r.chance(10) { "  ".to_owned() } else { format!("Title {k}") });
                let hidden = r.chance(15).then(|| t(r.below(120)));
                conv(c, &id, if is_group { "group" } else { "dm" }, title.as_deref(), (!is_group).then_some(other), hidden);
                let n_msgs = if r.chance(15) { 0 } else { r.below(25) };
                for i in 0..n_msgs {
                    let kind = r.pick(&KINDS);
                    let mut m = mk(&id, i, r.below(120), r.pick(&AUTHORS), kind, if kind == "text" || r.chance(20) { Some(r.pick(&BODIES)) } else { None });
                    if m.author.is_none() || m.author == Some("") { m.device = Some(r.pick(&["dev-mine", "dev-other"])); }
                    m.status = r.pick(&STATUS);
                    m.deleted = r.chance(10);
                    m.placeholder = r.chance(8);
                    if r.chance(5) { m.body = None; }
                    if kind == "text" && r.chance(5) { m.content = "{\"type\":\"text\",\"sticker\":{\"id\":\"wave\",\"name\":\"wave\"}}".into(); }
                    put(c, &m);
                }
                if r.chance(60) { set_read(c, &id, Some(t(r.below(130)))); } else if r.chance(10) { set_read(c, &id, Some(String::new())); }
                for _ in 0..r.below(3) {
                    let _ = repo::add_reaction_alert(c, &repo::ReactionAlert { conversation_id: id.clone(), reactor_user_id: r.pick(&["me", "u1", "u2"]).into(), target_id: format!("{id}-0"), emoji: r.pick(&["👍", "❤", "🎉"]).into(), order_at: t(r.below(130)) });
                }
            }
            c.execute_batch("COMMIT").unwrap();
            if r.chance(40) { repo::meta_set(c, "key_warn:u1", "1").unwrap(); }
            if r.chance(30) { repo::meta_set(c, "identity_warn:u3", "{}").unwrap(); }
        });
        if kw { e.engine.set_setting("notif.keywords", Some("deploy\nlunch")).unwrap(); }
        for k in 0..n_chats {
            let id = format!("c{k}");
            match r.below(6) {
                0 => e.engine.set_chat_notif_mode(&id, cl_sync::server_ext::NotifMode::None).unwrap(),
                1 => e.engine.set_chat_notif_mode(&id, cl_sync::server_ext::NotifMode::Mentions).unwrap(),
                2 => { e.engine.mute_set(&id, cl_sync::timed_mute::MuteDuration::Forever).unwrap(); }
                _ => {}
            }
        }
        assert_parity(&e, &format!("seed {seed} (chats {n_chats}, keywords {kw})"));
        let _ = std::fs::remove_dir_all(d);
    }
}
