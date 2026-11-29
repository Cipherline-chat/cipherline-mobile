//! perf-2: `messages()` (now `shape_page`) and `messages_delta` against a FROZEN COPY of the pre-perf-2 `messages()` (`messages_legacy`, verbatim),
//! through every kind of change a thread page sees. For each step: legacy == new full read == (held rows merged with the delta), and the delta
//! returned only what changed. Also a timing comparison (`cargo test -p cl-ffi --release message_page -- --nocapture`).
use super::*;
use std::collections::HashMap;
use std::time::Instant;

const CONV: &str = "dm1";
const PAGE: u32 = 120;

impl ClEngine {
    /// A page of a conversation, oldest first: the newest `limit`, or those before `before_order_at`.
    fn messages_legacy(&self, conversation_id: String, before_order_at: Option<String>, limit: u32) -> Vec<MessageFfi> {
        let me = self.engine.user_id().unwrap_or_default();
        let windows = self.engine.chat_windows(&conversation_id);
        let read_at = (self.engine.chat_type(&conversation_id) == "dm").then(|| self.engine.dm_read_at(&conversation_id)).flatten();
        let auto_mode = self.engine.image_auto_load();
        // A server channel shows the server nickname (desktop serverMemberNicknames).
        let nicks = self.engine.channel_nicknames(&conversation_id);
        Some(self.engine.with_read(|s| {
            let c = s.conn();
            let rows = repo::messages_before(c, &conversation_id, before_order_at.as_deref(), limit).unwrap_or_default();
            // Desktop `isOwnRow`: a row without a user id is ours when its device is one of ours.
            let own_devs = cl_sync::own_author::own_devices(c);
            // A DM's other side degrades to the chat's title when their profile row is not cached yet.
            let dm_peer = repo::conversation(c, &conversation_id).ok().flatten().filter(|cv| cv.kind == "dm")
                .and_then(|cv| cv.other_user_id.zip(cv.title.filter(|t| !t.trim().is_empty())));
            // perf-1: the page's reactions / pins / unsaved-at / media in ONE statement each (it was four small queries per message, and
            // `is_pinned` scanned the whole pins table each time), and a name looked up once per person per page, not once per row.
            let (mut reacts, pinned_set, unsaved, mut medias) = {
                let ids: Vec<&str> = rows.iter().map(|m| m.id.as_str()).collect();
                let attach: Vec<&str> = rows.iter().filter(|m| m.kind == "attachment").map(|m| m.id.as_str()).collect();
                (repo::reactions_for(c, &ids).unwrap_or_default(), repo::pinned_among(c, &ids).unwrap_or_default(),
                 repo::unsaved_at_for(c, &ids).unwrap_or_default(), repo::media_for_messages(c, &attach).unwrap_or_default())
            };
            let names: std::cell::RefCell<std::collections::HashMap<String, Option<String>>> = Default::default();
            let user_name = |u: &str| -> Option<String> { names.borrow_mut().entry(u.to_owned()).or_insert_with(|| repo::user_name(c, u).ok().flatten()).clone() };
            rows.into_iter()
                .map(|mut m| {
                    if m.author_user_id.as_deref().is_none_or(str::is_empty) && cl_sync::own_author::is_mine(None, m.author_device_id.as_deref(), &me, &own_devs) {
                        m.author_user_id = Some(me.clone());
                    }
                    let mut counts: Vec<ReactionFfi> = Vec::new();
                    for (user, emoji) in reacts.remove(&m.id).unwrap_or_default() {
                        let who = user_name(&user).unwrap_or_else(|| if user == me { "You".into() } else { "Unknown".into() });
                        match counts.iter_mut().find(|r| r.emoji == emoji) {
                            Some(r) => { r.count += 1; r.mine |= user == me; r.names.push(who); }
                            None => counts.push(ReactionFfi { emoji, count: 1, mine: user == me, names: vec![who] }),
                        }
                    }
                    let reply = m.reply_to_id.as_deref().map(|r| cl_sync::reply::preview(c, &m.conversation_id, r));
                    let name = |id: &Option<String>| id.as_deref().and_then(|u| nicks.get(u).cloned().or_else(|| user_name(u))
                        .or_else(|| dm_peer.as_ref().filter(|(o, _)| o == u).map(|(_, t)| t.clone()))
                        // Your own name before your profile row is cached: "You", never a stranger's label.
                        .or_else(|| (u == me).then(|| "You".to_owned())));
                    let attachment = if m.kind == "attachment" {
                        let v: serde_json::Value = serde_json::from_str(&m.content_json).unwrap_or_default();
                        let fname = v.get("filename").and_then(|f| f.as_str()).map(cl_sync::media::sanitize_filename).unwrap_or_else(|| "file".into());
                        medias.remove(&m.id).map(|md| AttachmentFfi {
                            attachment_id: md.attachment_id,
                            kind: cl_sync::preview::classify(&md.mime, &fname).into(),
                            executable: cl_sync::preview::is_executable(&fname),
                            mime: md.mime,
                            byte_size: md.byte_size,
                            state: md.state,
                            width: md.width,
                            height: md.height,
                            error: md.error,
                            filename: fname,
                        })
                    } else {
                        None
                    };
                    let unsaved_at = unsaved.get(&m.id).copied();
                    let pinned = pinned_set.contains(&m.id);
                    let ret = cl_sync::retention::row_retention(&m.kind, &m.sent_at, &m.order_at, m.saved, unsaved_at, &windows);
                    // (msg-styles: the card fields are new; shaped by the same function as the live path.)
                    let (card_style, card) = super::card_style_ffi::row_card(&m.kind, &m.content_json, self.row_card_mode(&conversation_id));
                    MessageFfi {
                        card_style,
                        card,
                        saved: ret.saved,
                        save_glyph: ret.explicit && !pinned,
                        pinned,
                        seen: false,
                        invite_code: (m.kind == "server_invite").then(|| serde_json::from_str::<serde_json::Value>(&m.content_json).ok()
                            .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_owned))
                            .filter(|c| !c.is_empty() && c.len() <= 64 && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))).flatten(),
                        safety: (m.kind == "safety_number").then(|| serde_json::from_str::<serde_json::Value>(&m.content_json).ok()
                            .and_then(|v| cl_sync::safety::parse_card(&v))).flatten()
                            .map(|(user_id, code, device_count)| SafetyCardFfi { code_formatted: cl_crypto::verification::format_contact_code(&code), user_id, code, device_count }),
                        embeds: if m.kind == "text" { m.body_text.as_deref().map(|t| {
                            // (embeds-render 2026-11-23: the row's embeds became desktop's embed row — sender previews + local embeds.)
                            let raw = serde_json::from_str::<serde_json::Value>(&m.content_json).ok();
                            cl_sync::embeds::row_embeds(t, raw.as_ref().and_then(|v| v.get("embeds")), &auto_mode, self.engine.show_embeds()).into_iter().map(embed_ffi).collect()
                        }).unwrap_or_default() } else { vec![] },
                        hide_text: m.kind == "text" && m.body_text.as_deref().is_some_and(cl_sync::embeds::hides_text),
                        bare_media: m.kind == "text" && m.body_text.as_deref().is_some_and(|t| cl_sync::embeds::is_bare_media_link(t, serde_json::from_str::<serde_json::Value>(&m.content_json).ok().as_ref().and_then(|v| v.get("embeds")))),
                        klipy: (m.kind == "klipy_gif").then(|| serde_json::from_str::<serde_json::Value>(&m.content_json).ok()
                            .and_then(|v| cl_sync::klipy::parse_ref(&v))).flatten().map(gif_ffi),
                        // The sweep never removes a message that has not been sent (it is still in the
                        // outbox, or waiting for Retry / Discard), so it shows no countdown.
                        expires_at_ms: if pinned || m.status == "pending" || m.status == "failed" { None } else { ret.expires_at_ms },
                        attachment,
                        call: (m.kind == "call_key").then(|| serde_json::from_str::<serde_json::Value>(&m.content_json).ok()
                            .and_then(|v| v.get("call_id").and_then(|c| c.as_str()).map(str::to_owned)))
                            .flatten().map(|id| call_row_ffi(self.engine.call_row(&id))),
                        system_text: (m.kind == "system").then(|| cl_sync::system_rows::system_row_line_on(c, &m.content_json)).flatten(),
                        system_tint: if m.kind == "system" { serde_json::from_str::<serde_json::Value>(&m.content_json).ok().map(|v| cl_sync::system_rows::tint(&v)).unwrap_or("none").into() } else { "none".into() },
                        author_name: name(&m.author_user_id),
                        reply_to_author: reply.as_ref().filter(|r| r.state == "ok").and_then(|r| name(&r.author_user_id)),
                        reply_to_snippet: reply.as_ref().filter(|r| r.state == "ok").map(|r| r.snippet.clone()),
                        reply_to_target_id: reply.as_ref().and_then(|r| r.target_id.clone()),
                        reply_to_state: reply.as_ref().map(|r| r.state.to_owned()).unwrap_or_default(),
                        is_mine: m.author_user_id.as_deref() == Some(me.as_str()),
                        edited: m.edited_at.is_some(),
                        id: m.id,
                        conversation_id: m.conversation_id,
                        // (Discord import: an ordinary row has no imported view; the key is its author, the shown time its order time.)
                        imported: None,
                        author_key: m.author_user_id.clone().unwrap_or_default(),
                        shown_at: m.order_at.clone(),
                        author_user_id: m.author_user_id,
                        kind: m.kind,
                        content_json: m.content_json,
                        // Wire mention tokens never reach the screen (desktop mentionsToDisplayText).
                        body_text: m.body_text.as_deref().map(cl_sync::text::mentions_to_display),
                        body_raw: m.body_text.clone(),
                        sent_at: m.sent_at,
                        order_at: m.order_at,
                        status: m.status,
                        placeholder: m.placeholder,
                        reply_to_id: m.reply_to_id,
                        reactions: counts,
                    }
                })
                .collect::<Vec<MessageFfi>>()
        }))
        .map(|mut v| {
            // Desktop: walk back to your last message sent at or before their read time.
            if let Some(at) = read_at {
                if let Some(m) = v.iter_mut().rev().find(|m| m.is_mine && m.status == "sent"
                    && cl_crypto::time::parse_iso_ms(&m.sent_at).is_some_and(|t| t <= at)) {
                    m.seen = true;
                }
            }
            v
        })
        .unwrap_or_default()
    }


}

fn temp_dir(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("cl-msgpage-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(tag: &str) -> (Arc<ClEngine>, PathBuf) {
    let d = temp_dir(tag);
    let e = ClEngine::open(EngineSettings {
        db_path: d.join("core.db").to_string_lossy().into(), db_key: vec![7u8; 32],
        api_base_url: "http://127.0.0.1:9/v1".into(), ws_url: "ws://127.0.0.1:9/v1/ws".into(), app_version: "0.0.0".into(), platform: "test".into(),
        device_name: "test".into(), attest_secret: None, extra_roots_pem: None, media_dir: d.join("media").to_string_lossy().into(), resolve_overrides: vec![],
    }).unwrap();
    (e, d)
}

fn iso(i: usize) -> String { format!("2026-02-01T{:02}:{:02}:{:02}.{:03}Z", 8 + (i / 3600) % 12, (i / 60) % 60, i % 60, (i * 7) % 1000) }

fn msg(i: usize, kind: &str, author: &str, body: Option<&str>, content: &str) -> repo::Message {
    repo::Message {
        id: format!("m{i:04}"), conversation_id: CONV.into(), author_user_id: Some(author.into()), author_device_id: None, kind: kind.into(),
        content_json: content.into(), body_text: body.map(str::to_owned), sent_at: iso(i), order_at: iso(i),
        status: if author == "me" { "sent" } else { "received" }.into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
    }
}

/// ~160 rows of every shape the thread shows.
fn seed(e: &ClEngine) {
    e.engine.with_store(|s| {
        let c = s.conn();
        repo::meta_set(c, "user_id", "me").unwrap();
        repo::upsert_user(c, "me", Some("meuser"), Some("Me Myself")).unwrap();
        repo::upsert_user(c, "u2", Some("bob"), Some("Bob")).unwrap();
        repo::upsert_user(c, "u3", Some("cat"), Some("Cat")).unwrap();
        repo::upsert_conversation(c, &repo::Conversation { id: CONV.into(), kind: "dm".into(), title: Some("Bobby".into()), other_user_id: Some("u2".into()), created_at: iso(0), last_order_at: None, hidden_at: None }).unwrap();
        c.execute_batch("BEGIN").unwrap();
        for i in 1..=160usize {
            let who = if i % 3 == 0 { "me" } else { "u2" };
            let mut m = match i % 16 {
                1 => msg(i, "text", who, Some(&format!("see https://example.com/page/{i} and https://i.imgur.com/abc{i}.png ok")), "{\"type\":\"text\"}"),
                2 => msg(i, "text", who, Some(&"long ".repeat(700)), "{\"type\":\"text\",\"font\":\"mono\"}"),
                3 => msg(i, "text", who, Some("hi <@u:u2:Bob> and **bold** :wave:"), "{\"type\":\"text\"}"),
                4 => msg(i, "attachment", who, None, "{\"type\":\"attachment\",\"filename\":\"pic.png\",\"mime\":\"image/png\"}"),
                5 => msg(i, "klipy_gif", who, None, "{\"type\":\"klipy_gif\",\"slug\":\"abc123\",\"media\":{\"url\":\"https://static.klipy.com/x.gif\",\"width\":10,\"height\":10,\"mime\":\"image/gif\"}}"),
                6 => msg(i, "server_invite", who, None, "{\"type\":\"server_invite\",\"code\":\"abcDEF12\"}"),
                7 => msg(i, "safety_number", who, None, "{\"user_id\":\"u2\",\"code\":\"12345 67890\",\"device_count\":2}"),
                8 => msg(i, "system", "u3", None, "{\"type\":\"member_joined\",\"user_id\":\"u3\"}"),
                9 => msg(i, "call_key", who, None, "{\"call_id\":\"call1\"}"),
                10 => msg(i, "text", who, Some("https://youtu.be/dQw4w9WgXcQ"), "{\"type\":\"text\"}"),
                11 => { let mut m = msg(i, "text", who, Some("a reply"), "{\"type\":\"text\"}"); m.reply_to_id = Some(format!("m{:04}", i - 5)); m }
                12 => { let mut m = msg(i, "text", who, Some("unreadable"), "{\"reason\":\"no key\"}"); m.placeholder = true; m }
                13 => { let mut m = msg(i, "text", "me", Some("not yet sent"), "{\"type\":\"text\"}"); m.status = "pending".into(); m }
                _ => msg(i, "text", who, Some(&format!("message number {i}")), "{\"type\":\"text\"}"),
            };
            if i == 150 { m.author_user_id = None; m.author_device_id = Some("someone-else".into()); }
            repo::insert_message(c, &m).unwrap();
            if i % 16 == 4 {
                repo::ensure_media(c, &repo::Media { attachment_id: format!("a{i}"), message_id: m.id.clone(), conversation_id: CONV.into(), mime: "image/png".into(), byte_size: 10, state: "remote".into(), width: Some(4), height: Some(3), error: None }).unwrap();
            }
            if i % 9 == 0 { repo::set_reaction(c, &m.id, "u2", "👍", true).unwrap(); repo::set_reaction(c, &m.id, "me", "👍", true).unwrap(); repo::set_reaction(c, &m.id, "u3", "🎉", true).unwrap(); }
            if i % 20 == 0 { repo::apply_pin_op(c, CONV, &m.id, true, 100 + i as i64).unwrap(); }
            if i % 25 == 0 { repo::set_saved(c, &m.id, i % 50 == 0, 5000 + i as i64).unwrap(); }
        }
        c.execute_batch("COMMIT").unwrap();
    });
}

/// What a caller holds between reloads.
#[derive(Default)]
struct Held { rows: HashMap<String, (MessageFfi, u64)> }

impl Held {
    fn known(&self) -> Vec<MessageStampFfi> { self.rows.iter().map(|(id, (_, st))| MessageStampFfi { id: id.clone(), stamp: *st }).collect() }
    /// Merge a delta exactly as the Kotlin caller does: new/changed rows from the delta, the rest from what is held.
    fn apply(&mut self, d: MessagePageFfi) -> Vec<MessageFfi> {
        let mut fresh: HashMap<String, MessageFfi> = d.rows.into_iter().map(|r| (r.id.clone(), r)).collect();
        let mut out = Vec::new();
        let mut next = HashMap::new();
        for s in d.stamps {
            let row = fresh.remove(&s.id).or_else(|| self.rows.get(&s.id).map(|(r, _)| r.clone())).unwrap_or_else(|| panic!("row {} neither returned nor held", s.id));
            next.insert(s.id, (row.clone(), s.stamp));
            out.push(row);
        }
        self.rows = next;
        out
    }
}

/// legacy == full == merged delta; returns (rows the delta sent, the ids it sent).
fn check(e: &ClEngine, held: &mut Held, what: &str) -> Vec<String> {
    let legacy = e.messages_legacy(CONV.into(), None, PAGE);
    let full = e.messages(CONV.into(), None, PAGE);
    assert_eq!(legacy, full, "{what}: messages() must equal the frozen legacy implementation");
    let d = e.messages_delta(CONV.into(), None, PAGE, held.known());
    let sent: Vec<String> = d.rows.iter().map(|r| r.id.clone()).collect();
    let merged = held.apply(d);
    assert_eq!(merged, full, "{what}: held rows merged with the delta must equal a full read");
    sent
}

/// Rows the delta may always resend: their shape reads live state (call, system line, quoted message).
fn always_resent(e: &ClEngine) -> usize {
    e.messages(CONV.into(), None, PAGE).iter().filter(|m| m.kind == "call_key" || m.kind == "system" || m.reply_to_id.is_some()).count()
}

fn only(sent: &[String], expect: &[&str], always: usize, what: &str) {
    for x in expect { assert!(sent.iter().any(|s| s == x), "{what}: {x} changed and must be resent, got {sent:?}"); }
    assert!(sent.len() <= expect.len() + always, "{what}: only the changed rows (+{always} live-state rows) may be resent, got {} : {sent:?}", sent.len());
}

#[test]
fn every_change_to_a_page_is_seen_and_nothing_else_is_resent() {
    let (e, dir) = open("changes");
    seed(&e);
    let mut held = Held::default();
    let first = check(&e, &mut held, "first read");
    assert_eq!(first.len(), PAGE as usize, "nothing held: every row comes back");
    let always = always_resent(&e);
    assert!(always > 0, "the fixture must include live-state rows");

    let s = check(&e, &mut held, "unchanged");
    only(&s, &[], always, "unchanged");

    // A new message.
    e.engine.with_store(|st| repo::insert_message(st.conn(), &msg(161, "text", "u2", Some("brand new"), "{\"type\":\"text\"}")).unwrap());
    let s = check(&e, &mut held, "new message");
    only(&s, &["m0161"], always, "new message");
    // The window slides: the oldest row falls off, nothing else is resent.
    let s = check(&e, &mut held, "unchanged again");
    only(&s, &[], always, "unchanged again");

    // Edit (body + edited marker).
    e.engine.with_store(|st| repo::apply_edit(st.conn(), CONV, "m0160", "u2", "{\"type\":\"text\"}", "edited text https://example.org/x", &iso(900)).unwrap());
    only(&check(&e, &mut held, "edit"), &["m0160"], always, "edit");

    // Delete: the row leaves the page, nothing else changes.
    e.engine.with_store(|st| repo::apply_delete(st.conn(), CONV, "m0158", "u2").unwrap());
    let s = check(&e, &mut held, "delete");
    only(&s, &[], always, "delete");
    assert!(!held.rows.contains_key("m0158"));

    // Reactions: add, then remove.
    e.engine.with_store(|st| repo::set_reaction(st.conn(), "m0157", "u2", "❤", true).unwrap());
    only(&check(&e, &mut held, "reaction add"), &["m0157"], always, "reaction add");
    e.engine.with_store(|st| repo::set_reaction(st.conn(), "m0157", "u2", "❤", false).unwrap());
    only(&check(&e, &mut held, "reaction remove"), &["m0157"], always, "reaction remove");

    // Pin / unpin.
    e.engine.with_store(|st| repo::apply_pin_op(st.conn(), CONV, "m0156", true, 7000).unwrap());
    only(&check(&e, &mut held, "pin"), &["m0156"], always, "pin");
    e.engine.with_store(|st| repo::apply_pin_op(st.conn(), CONV, "m0156", false, 7001).unwrap());
    only(&check(&e, &mut held, "unpin"), &["m0156"], always, "unpin");

    // Save / unsave (starts the grace window).
    e.engine.with_store(|st| repo::set_saved(st.conn(), "m0155", true, 8000).unwrap());
    only(&check(&e, &mut held, "save"), &["m0155"], always, "save");
    e.engine.with_store(|st| repo::set_saved(st.conn(), "m0155", false, 8100).unwrap());
    only(&check(&e, &mut held, "unsave"), &["m0155"], always, "unsave");

    // msg-styles: an edit that changes ONLY the card style (same text) must redraw the row; so must removing it.
    let styled = |cs: &str| format!("{{\"type\":\"text\",\"card_style\":{cs}}}");
    let body = held.rows["m0154"].0.body_raw.clone();
    e.engine.with_store(|st| repo::apply_edit(st.conn(), CONV, "m0154", "u2", &styled(r##"{"v":1,"background":{"type":"solid","color":"#123456"}}"##), body.as_deref().unwrap_or(""), &iso(901)).unwrap());
    only(&check(&e, &mut held, "style added"), &["m0154"], always, "style added");
    assert!(held.rows["m0154"].0.card.is_some() && held.rows["m0154"].0.card_style.is_some());
    // Same text, same edited time: only the style differs.
    e.engine.with_store(|st| repo::apply_edit(st.conn(), CONV, "m0154", "u2", &styled(r##"{"v":1,"background":{"type":"solid","color":"#654321"}}"##), body.as_deref().unwrap_or(""), &iso(901)).unwrap());
    only(&check(&e, &mut held, "style changed"), &["m0154"], always, "style changed");
    assert_eq!(held.rows["m0154"].0.card.as_ref().map(|c| c.bg_color), Some(0xFF654321));
    // A hostile style (unknown version) on another row: stored, never drawn.
    e.engine.with_store(|st| repo::apply_edit(st.conn(), CONV, "m0153", "u2", &styled(r##"{"v":2,"text":"#fff"}"##), "x", &iso(902)).unwrap());
    only(&check(&e, &mut held, "hostile style"), &["m0153"], always, "hostile style");
    assert!(held.rows["m0153"].0.card.is_none() && held.rows["m0153"].0.card_style.is_none());
    // The reader's mode is a page-wide input: Plain hides every card (styled rows resend), Show all brings them back.
    e.engine.set_setting(cl_sync::card_style::MODE_SETTING, Some("plain")).unwrap();
    let s = check(&e, &mut held, "mode plain");
    assert!(s.iter().any(|x| x == "m0154"));
    assert!(held.rows["m0154"].0.card.is_none() && held.rows["m0154"].0.card_style.is_some(), "Plain: no card, the style is still known");
    e.engine.set_setting(cl_sync::card_style::MODE_SETTING, None).unwrap();
    check(&e, &mut held, "mode all");
    assert!(held.rows["m0154"].0.card.is_some());
    // Removing the style (an edit with card_style: null leaves plain content).
    e.engine.with_store(|st| repo::apply_edit(st.conn(), CONV, "m0154", "u2", "{\"type\":\"text\"}", body.as_deref().unwrap_or(""), &iso(901)).unwrap());
    only(&check(&e, &mut held, "style removed"), &["m0154"], always, "style removed");
    assert!(held.rows["m0154"].0.card.is_none());

    // Delivery state: pending -> sent (and a new order_at), -> failed.
    let pending: String = e.messages(CONV.into(), None, PAGE).iter().rev().find(|m| m.status == "pending").map(|m| m.id.clone()).unwrap();
    e.engine.with_store(|st| repo::set_message_status(st.conn(), &pending, "sent", None).unwrap());
    only(&check(&e, &mut held, "pending->sent"), &[pending.as_str()], always, "pending->sent");
    e.engine.with_store(|st| repo::set_message_status(st.conn(), &pending, "failed", None).unwrap());
    only(&check(&e, &mut held, "sent->failed"), &[pending.as_str()], always, "sent->failed");

    // A read receipt moves the "Seen" mark from one of my rows to a newer one (two rows change).
    let mine: Vec<String> = e.messages(CONV.into(), None, PAGE).iter().filter(|m| m.is_mine && m.status == "sent").map(|m| m.id.clone()).collect();
    let (older, newer) = (&mine[mine.len() - 6], &mine[mine.len() - 2]);
    let at = |id: &str| cl_crypto::time::parse_iso_ms(&e.messages(CONV.into(), None, PAGE).iter().find(|m| m.id == id).unwrap().sent_at).unwrap();
    e.engine.record_read_receipt_for_tests(CONV, "u2", at(older));
    only(&check(&e, &mut held, "seen"), &[older.as_str()], always, "seen");
    assert!(held.rows[older.as_str()].0.seen);
    e.engine.record_read_receipt_for_tests(CONV, "u2", at(newer));
    only(&check(&e, &mut held, "seen moves"), &[older.as_str(), newer.as_str()], always, "seen moves");
    assert!(held.rows[newer.as_str()].0.seen && !held.rows[older.as_str()].0.seen);

    // A person's profile name changes: their rows (and rows that name them in a reaction) change.
    e.engine.with_store(|st| repo::upsert_user(st.conn(), "u2", Some("bob"), Some("Robert")).unwrap());
    let s = check(&e, &mut held, "rename");
    assert!(s.len() > 20 && held.rows.values().filter(|(r, _)| r.author_name.as_deref() == Some("Robert")).count() > 20);

    // A media row changes state / size.
    let att = held.rows.values().find(|(r, _)| r.kind == "attachment").map(|(r, _)| r.clone()).unwrap();
    e.engine.with_store(|st| { repo::set_media_state(st.conn(), &att.attachment.as_ref().unwrap().attachment_id, "cached", None).unwrap(); repo::set_media_dims(st.conn(), &att.attachment.as_ref().unwrap().attachment_id, 640, 480).unwrap(); });
    only(&check(&e, &mut held, "media"), &[att.id.as_str()], always, "media");

    // Expiry: the chat's retention windows change, so every row's countdown does.
    e.engine.set_chat_retention(CONV, Some(&cl_sync::retention::ChatWindows { message: "1wk".into(), attachment: "1wk".into() })).unwrap();
    let s = check(&e, &mut held, "retention windows");
    assert!(s.len() > 50, "a window change moves every unsaved row's expiry (resent {})", s.len());
    assert!(held.rows.values().any(|(r, _)| r.expires_at_ms.is_some()));

    // The image auto-load setting changes how image links embed.
    e.engine.set_setting("privacy.image_auto_load", Some("never")).unwrap();
    let s = check(&e, &mut held, "auto-load");
    assert!(s.len() > 5);

    // An older page, with and without what is held.
    let oldest = held.rows.values().map(|(r, _)| r.order_at.clone()).min().unwrap();
    let older_page = e.messages_delta(CONV.into(), Some(oldest.clone()), 40, held.known());
    assert_eq!(older_page.rows.len(), older_page.stamps.len(), "none of the older rows is held, all come back");
    let legacy = e.messages_legacy(CONV.into(), Some(oldest.clone()), 40);
    assert_eq!(older_page.rows, legacy);
    // A bigger window than what is held (the caller asks max(PAGE, rows held) after scrolling back).
    let mut held2 = Held::default();
    let big = e.messages_delta(CONV.into(), None, 150, held2.known());
    let merged = held2.apply(big);
    assert_eq!(merged, e.messages_legacy(CONV.into(), None, 150));
    let big2 = e.messages_delta(CONV.into(), None, 160, held2.known());
    assert!(big2.rows.len() <= always + 12 + 10, "growing the window sends the new rows, not the old ones ({} sent)", big2.rows.len());
    assert_eq!(held2.apply(big2), e.messages_legacy(CONV.into(), None, 160));

    // A stale stamp (what the caller holds is from before a change) is simply a different stamp: the row is resent.
    let mut stale = held.known();
    for k in stale.iter_mut() { k.stamp ^= 1; }
    let d = e.messages_delta(CONV.into(), None, PAGE, stale);
    assert_eq!(d.rows.len(), d.stamps.len());
    // Unknown ids / a stamp for a row that is not on the page are ignored.
    let d = e.messages_delta(CONV.into(), None, PAGE, vec![MessageStampFfi { id: "nope".into(), stamp: 1 }]);
    assert_eq!(d.rows.len(), d.stamps.len());
    drop(e);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_dm_title_stands_in_for_an_uncached_profile_and_a_group_nickname_is_followed() {
    let (e, dir) = open("names");
    seed(&e);
    // The other side's profile row is gone: the chat title stands in for the name.
    e.engine.with_store(|st| { st.conn().execute("DELETE FROM users WHERE id = 'u2'", []).unwrap(); });
    let mut held = Held::default();
    check(&e, &mut held, "title fallback");
    assert!(held.rows.values().any(|(r, _)| r.author_name.as_deref() == Some("Bobby")));
    e.engine.with_store(|st| repo::upsert_conversation(st.conn(), &repo::Conversation { id: CONV.into(), kind: "dm".into(), title: Some("Bobby Two".into()), other_user_id: Some("u2".into()), created_at: iso(0), last_order_at: None, hidden_at: None }).unwrap());
    let s = check(&e, &mut held, "title changed");
    assert!(s.len() > 20);
    drop(e);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn timing_old_full_read_vs_the_delta() {
    let (e, dir) = open("timing");
    seed(&e);
    let mut held = Held::default();
    check(&e, &mut held, "first");
    let t = Instant::now();
    for _ in 0..30 { let _ = e.messages_legacy(CONV.into(), None, PAGE); }
    let old = t.elapsed() / 30;
    let t = Instant::now();
    for _ in 0..30 { let _ = e.messages(CONV.into(), None, PAGE); }
    let new_full = t.elapsed() / 30;
    let known = held.known();
    let t = Instant::now();
    for _ in 0..30 { let _ = e.messages_delta(CONV.into(), None, PAGE, known.clone()); }
    let delta = t.elapsed() / 30;
    // Where the unchanged-page time goes: the row read, the batched side data, the rest (names, stamps, the live-state rows reshaped).
    let (rows_t, side_t) = e.engine.with_read(|s| {
        let c = s.conn();
        let t = Instant::now();
        let mut rows = Vec::new();
        for _ in 0..30 { rows = repo::messages_before(c, CONV, None, PAGE).unwrap(); }
        let rows_t = t.elapsed() / 30;
        let ids: Vec<&str> = rows.iter().map(|m| m.id.as_str()).collect();
        let attach: Vec<&str> = rows.iter().filter(|m| m.kind == "attachment").map(|m| m.id.as_str()).collect();
        let t = Instant::now();
        for _ in 0..30 { let _ = (repo::reactions_for(c, &ids), repo::pinned_among(c, &ids), repo::unsaved_at_for(c, &ids), repo::media_for_messages(c, &attach)); }
        (rows_t, t.elapsed() / 30)
    });
    println!("PERF2 phases: messages_before({PAGE}) {rows_t:?} | side data {side_t:?}");
    println!("PERF2 page of {PAGE}: legacy messages() {old:?} | messages() now {new_full:?} | messages_delta, nothing changed {delta:?}");
    drop(e);
    let _ = std::fs::remove_dir_all(dir);
}

// ── Discord import: the author line of an imported row ──────────────────────────────────────────

const AUTH_A: &str = "11111111-2222-4333-8444-555555555555";
const AUTH_B: &str = "66666666-2222-4333-8444-555555555555";
const IMP: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

fn block(author: &str, name: &str) -> String {
    format!("{{\"type\":\"text\",\"imported_from\":{{\"v\":1,\"source\":\"discord\",\"author_ref\":\"{author}\",\"kind\":\"user\",\"name\":\"{name}\",\"username\":\"nelly_92\",\"original_ts\":\"2024-03-01T10:00:00Z\"}}}}")
}

#[test]
fn an_imported_row_shows_its_original_author_and_only_when_the_server_marked_it() {
    let (e, dir) = open("import");
    seed(&e);
    // (the seed's own rows are 1..=160: ours start at 500)
    e.engine.with_store(|s| {
        let c = s.conn();
        let mut put = |i: usize, author: &str, content: String, body: &str, mark: Option<(&str, Option<&str>)>| {
            let m = msg(i, "text", author, Some(body), &content);
            repo::insert_message(c, &m).unwrap();
            repo::set_server_id(c, &m.id, &format!("srv-{i}")).unwrap();
            if let Some((aid, claimed)) = mark {
                repo::set_import_mark(c, &format!("srv-{i}"), CONV, &repo::ImportMarkRow { import_id: IMP.into(), author_id: aid.into(), claimed_user_id: claimed.map(str::to_owned) }).unwrap();
            }
        };
        put(500, "u3", block(AUTH_A, "Nelly"), "from nelly", Some((AUTH_A, None)));           // unclaimed, imported by Cat
        put(501, "u3", block(AUTH_B, "Bobby Imported"), "from the claimed one", Some((AUTH_B, Some("u2"))));   // claimed by Bob
        put(502, "u3", block(AUTH_A, "Nelly"), "forged", None);                               // a block with NO server mark
        put(503, "me", block(AUTH_A, "Nelly"), "imported by me", Some((AUTH_A, None)));       // I imported it
        let mut r = msg(504, "text", "u2", Some("a reply"), "{\"type\":\"text\"}");
        r.reply_to_id = Some("m0500".into());
        repo::insert_message(c, &r).unwrap();
    });
    let page = e.messages_delta(CONV.into(), None, 600, vec![]);
    let by = |id: &str| page.rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id}"));
    let un = by("m0500");
    assert_eq!((un.author_name.as_deref(), un.author_user_id.as_deref(), un.is_mine), (Some("Nelly"), None, false), "unclaimed: the imported name, never a profile");
    assert_eq!(un.author_key, format!("import:{AUTH_A}"));
    assert_eq!(un.shown_at, "2024-03-01T10:00:00.000Z", "the original time is what the row shows");
    let imp = un.imported.as_ref().unwrap();
    assert_eq!((imp.claimed_user_id.clone(), imp.name.as_str(), imp.initial.as_str(), imp.importer_user_id.as_deref()), (None, "Nelly", "N", Some("u3")));
    let cl = by("m0501");
    assert_eq!((cl.author_name.as_deref(), cl.author_user_id.as_deref()), (Some("Bob"), Some("u2")), "claimed: exactly the Cipherline user");
    assert_eq!(cl.imported.as_ref().unwrap().claimed_user_id.as_deref(), Some("u2"));
    let forged = by("m0502");
    assert!(forged.imported.is_none(), "rule 1: an unmarked row cannot name another author");
    assert_eq!((forged.author_name.as_deref(), forged.author_user_id.as_deref(), forged.shown_at.as_str()), (Some("Cat"), Some("u3"), forged.order_at.as_str()));
    assert_eq!(forged.author_key, "u3");
    assert!(by("m0503").is_mine, "the importer keeps the rows they imported (Delete), unclaimed or not");
    assert!(!by("m0503").imported.as_ref().unwrap().claimed_user_id.is_some());
    assert_ne!(by("m0500").author_key, by("m0501").author_key, "two imported people never share a key");
    assert_ne!(by("m0500").author_key, by("m0502").author_key, "an imported author never groups with the importer's own message");
    assert_eq!(by("m0500").author_key, by("m0503").author_key, "the same imported author, whoever imported the row, is one author");
    assert_eq!(by("m0504").reply_to_author.as_deref(), Some("Nelly"), "a quote names the original author, like the header");
    // search shows the same author
    let hit = e.search_messages(CONV.into(), "from nelly".into());
    assert_eq!(hit[0].author_name.as_deref(), Some("Nelly"));
    // a claim lands: the delta returns exactly the claimed author's row again
    let known: Vec<MessageStampFfi> = page.stamps.clone();
    e.engine.with_store(|s| repo::set_author_claim(s.conn(), AUTH_A, Some("u2")).unwrap());
    let next = e.messages_delta(CONV.into(), None, 600, known);
    let changed: Vec<&str> = next.rows.iter().map(|r| r.id.as_str()).collect();
    for id in ["m0500", "m0503"] { assert!(changed.contains(&id), "{id} must be re-sent after the claim: {changed:?}"); }
    let now = next.rows.iter().find(|r| r.id == "m0500").unwrap();
    assert_eq!((now.author_name.as_deref(), now.author_user_id.as_deref()), (Some("Bob"), Some("u2")));
    // a CURRENT member with the same name makes the unclaimed one carry a handle
    e.engine.with_store(|s| { repo::set_author_claim(s.conn(), AUTH_A, None).unwrap(); repo::upsert_user(s.conn(), "u7", Some("nelly"), Some("Nelly")).unwrap(); });
    let last = e.messages_delta(CONV.into(), None, 600, vec![]);
    assert_eq!(last.rows.iter().find(|r| r.id == "m0500").unwrap().imported.as_ref().unwrap().suffix.as_deref(), Some("@nelly_92"), "rule 6: look-alike of a member");
    drop(e);
    let _ = std::fs::remove_dir_all(dir);
}

/// `cargo test -p cl-ffi conversation_list_timing -- --include-ignored --nocapture`: the Messages list read (`conversations()`) for a phone with
/// 300 DMs of 200 messages each. Debug build, relative numbers only.
#[test]
#[ignore = "timing"]
fn conversation_list_timing() {
    let (e, _d) = open("convlist");
    e.engine.with_store(|s| {
        let c = s.conn();
        repo::meta_set(c, "user_id", "me").unwrap();
        repo::upsert_user(c, "me", Some("meuser"), Some("Me Myself")).unwrap();
        c.execute_batch("BEGIN").unwrap();
        for k in 0..300usize {
            let id = format!("dm{k}");
            let other = format!("u{k}");
            repo::upsert_user(c, &other, Some(&format!("user{k}")), Some(&format!("User {k}"))).unwrap();
            repo::upsert_conversation(c, &repo::Conversation { id: id.clone(), kind: "dm".into(), title: None, other_user_id: Some(other.clone()), created_at: iso(0), last_order_at: None, hidden_at: None }).unwrap();
            for i in 1..=200usize {
                let mut m = msg(i, "text", if i % 3 == 0 { "me" } else { &other }, Some(&format!("message {i} of chat {k}")), "{\"type\":\"text\"}");
                m.id = format!("c{k}-{i}"); m.conversation_id = id.clone();
                repo::insert_message(c, &m).unwrap();
            }
        }
        c.execute_batch("COMMIT").unwrap();
    });
    // A phone that keeps up with its chats: everything read (the unread scan is then empty), not 133 unread per chat.
    e.engine.with_store(|s| { s.conn().execute_batch("UPDATE conversations SET read_at = last_order_at").unwrap(); });
    let _ = e.conversations();
    let ids: Vec<String> = (0..300).map(|k| format!("dm{k}")).collect();
    let part = |label: &str, f: &dyn Fn(&str)| { let t = Instant::now(); for id in &ids { f(id); } println!("  {label}: {:?} for 300 chats", t.elapsed()); };
    part("last_message", &|id| { let _ = e.engine.with_read(|s| repo::last_message(s.conn(), id)); });
    part("unread_count", &|id| { let _ = e.engine.unread_count(id); });
    part("mention_count", &|id| { let _ = e.engine.mention_count(id); });
    part("chat_notif_mode", &|id| { let _ = e.engine.chat_notif_mode(id); });
    part("key_warning", &|_| { let _ = e.engine.key_warning("u1"); });
    part("user_name", &|_| { let _ = e.engine.user_name("u1"); });
    let t = Instant::now();
    let mut n = 0;
    for _ in 0..5 { n = e.conversations().len(); }
    println!("conversations() x5, {n} chats: {:?} ({:?} each)", t.elapsed(), t.elapsed() / 5);
    e.engine.with_read(|s| {
        let c = s.conn();
        let tm = |label: &str, f: &dyn Fn()| { let t = Instant::now(); for _ in 0..5 { f(); } println!("  batch {label}: {:?}", t.elapsed() / 5); };
        tm("conversations", &|| { let _ = repo::conversations(c); });
        tm("last_messages_all", &|| { let _ = repo::last_messages_all(c); });
        tm("list_counts_all", &|| { let _ = repo::list_counts_all(c, "me", true); });
        tm("meta key_warn", &|| { let _ = repo::meta_map_with_prefix(c, "key_warn:"); });
        tm("names", &|| { let _ = repo::user_names_for(c, &["u1", "u2"]); });
    });
    println!("  batch notif modes: {:?}", { let t = Instant::now(); let _ = e.engine.chat_notif_modes_all(); t.elapsed() });
    // The pre-speed-lane read (one `conversation_row` of per-chat statements per chat) in the same process, same load: the "before".
    let t = Instant::now();
    for _ in 0..5 { n = e.conversations_reference().len(); }
    println!("conversations_reference() x5, {n} chats: {:?} ({:?} each)  <- before the speed lane", t.elapsed(), t.elapsed() / 5);
    let t = Instant::now();
    for _ in 0..5 { n = e.conversations().len(); }
    println!("conversations() x5, {n} chats: {:?} ({:?} each)  <- after", t.elapsed(), t.elapsed() / 5);
}
