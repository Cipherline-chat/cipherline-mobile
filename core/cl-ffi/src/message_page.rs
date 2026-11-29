//! perf-2: the thread page, shaped in ONE place, with a per-row stamp so a row that has not changed need not be shaped, lowered across the FFI
//! or lifted again when the next message arrives.
//!
//! Why: while a chat is open every event re-read the newest 120 rows (and more once the person had scrolled back: the caller asked for
//! `max(PAGE, rows held)`), shaped every one and sent all of it over the FFI, to change one row. `messages_delta` takes the (id, stamp) of the
//! rows the caller already holds and shapes + returns only the rows whose stamp differs; the caller keeps the rest from its own list.
//!
//! The stamp is a hash of EVERY input the shaped row is a function of, so "same stamp" means "the row would come out byte-identical":
//!   * the stored row, destructured exhaustively (a new `Message` field is a compile error here, not a stale row);
//!   * the row's reactions with the names resolved now, its pin, its unsaved-at, its media row;
//!   * the resolved author name (nickname / profile name / DM title / "You"), whether it is the "Seen" row, and the page-wide inputs
//!     (viewer, image auto-load mode, the chat's retention windows).
//! A row whose shape also reads OTHER live state is never skipped, so its stamp is not trusted: `call_key` (live call state), `system`
//! (names resolved at read time) and replies (the quoted message's current state). `messages()` is this same code with no known rows, so it is
//! byte-identical to before by construction; `message_page_tests.rs` compares it with a frozen copy of the old implementation as well.
use super::*;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// What the caller holds for one row: its id and the stamp it was returned with.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct MessageStampFfi {
    pub id: String,
    pub stamp: u64,
}

/// A page, oldest first: every row's (id, stamp) in order, and the full row ONLY for the ones the caller did not already hold unchanged.
#[derive(uniffi::Record)]
pub struct MessagePageFfi {
    pub stamps: Vec<MessageStampFfi>,
    pub rows: Vec<MessageFfi>,
    /// Diagnostics for the perf tracer (microseconds spent in the core): chat-wide lookups, the row read, the batched side data, shaping + stamping.
    pub timing_us: Vec<u64>,
}

#[derive(Default)]
pub(super) struct PageTiming { pub pre: u64, pub read: u64, pub side: u64, pub shape: u64 }

pub(super) struct PageRow {
    pub id: String,
    pub stamp: u64,
    /// None = the caller's copy (same id, same stamp) is still exact.
    pub row: Option<MessageFfi>,
}

/// Kinds / shapes whose output reads live state beyond the stamped inputs: always shaped, never skipped.
fn trusts_stamp(kind: &str, reply_to_id: Option<&str>) -> bool {
    kind != "call_key" && kind != "system" && reply_to_id.is_none()
}

#[allow(clippy::too_many_arguments)]
fn row_stamp(m: &repo::Message, counts: &[ReactionFfi], pinned: bool, unsaved_at: Option<i64>, media: Option<&repo::Media>, author_name: Option<&str>, seen: bool, imported: Option<&discord_ffi::ImportedAuthorFfi>, ctx: u64) -> u64 {
    let mut h = DefaultHasher::new();
    ctx.hash(&mut h);
    let repo::Message { id, conversation_id, author_user_id, author_device_id, kind, content_json, body_text, sent_at, order_at, status, edited_at, deleted, placeholder, saved, reply_to_id } = m;
    (id, conversation_id, author_user_id, author_device_id, kind, content_json, body_text).hash(&mut h);
    (sent_at, order_at, status, edited_at, deleted, placeholder, saved, reply_to_id).hash(&mut h);
    for r in counts {
        (&r.emoji, r.count, r.mine, &r.names).hash(&mut h);
    }
    counts.len().hash(&mut h);
    (pinned, unsaved_at, author_name, seen).hash(&mut h);
    // The imported author (name, claim, handle suffix, picture) is a function of the server's mark and the roster, not of the row alone.
    format!("{imported:?}").hash(&mut h);
    match media {
        Some(repo::Media { attachment_id, message_id, conversation_id, mime, byte_size, state, width, height, error }) => {
            (1u8, attachment_id, message_id, conversation_id, mime).hash(&mut h);
            (byte_size, state, width, height, error).hash(&mut h)
        }
        None => 0u8.hash(&mut h),
    }
    h.finish()
}

impl ClEngine {
    /// The newest `limit` rows (or those before `before_order_at`), oldest first, shaped for the screen. With `known` (id -> stamp the caller
    /// holds) a row whose stamp matches comes back as `row: None`.
    pub(super) fn shape_page(&self, conversation_id: &str, before_order_at: Option<&str>, limit: u32, known: Option<&HashMap<&str, u64>>) -> (Vec<PageRow>, PageTiming) {
        let t0 = std::time::Instant::now();
        let me = self.engine.user_id().unwrap_or_default();
        let windows = self.engine.chat_windows(conversation_id);
        let read_at = (self.engine.chat_type(conversation_id) == "dm").then(|| self.engine.dm_read_at(conversation_id)).flatten();
        let auto_mode = self.engine.image_auto_load();
        let show_embeds = self.engine.show_embeds();
        // A server channel shows the server nickname (desktop serverMemberNicknames).
        let nicks = self.engine.channel_nicknames(conversation_id);
        // Card styles resolve in the reader's mode and the server's setting: both are page-wide inputs of the shaped row.
        let card_mode = self.row_card_mode(conversation_id);
        let ctx = {
            let mut h = DefaultHasher::new();
            (&me, &auto_mode, show_embeds, format!("{windows:?}"), card_mode.as_str()).hash(&mut h);
            h.finish()
        };
        let pre = t0.elapsed().as_micros() as u64;
        self.engine.with_read(|s| {
            let t1 = std::time::Instant::now();
            let c = s.conn();
            // (the page and each row's unsaved-at in one statement: perf-2)
            let (mut rows, unsaved) = repo::messages_before_with_unsaved(c, conversation_id, before_order_at, limit).unwrap_or_default();
            let read = t1.elapsed().as_micros() as u64;
            // Desktop `isOwnRow`: a row without a user id is ours when its device is one of ours.
            let own_devs = cl_sync::own_author::own_devices(c);
            for m in rows.iter_mut() {
                if m.author_user_id.as_deref().is_none_or(str::is_empty) && cl_sync::own_author::is_mine(None, m.author_device_id.as_deref(), &me, &own_devs) {
                    m.author_user_id = Some(me.clone());
                }
            }
            // Desktop: walk back to your last message sent at or before their read time.
            let seen_idx = read_at.and_then(|at| rows.iter().rposition(|m| m.author_user_id.as_deref() == Some(me.as_str()) && m.status == "sent"
                && cl_crypto::time::parse_iso_ms(&m.sent_at).is_some_and(|t| t <= at)));
            // A DM's other side degrades to the chat's title when their profile row is not cached yet.
            let dm_peer = repo::conversation(c, conversation_id).ok().flatten().filter(|cv| cv.kind == "dm")
                .and_then(|cv| cv.other_user_id.zip(cv.title.filter(|t| !t.trim().is_empty())));
            // perf-1: the page's reactions / pins / unsaved-at / media in ONE statement each (it was four small queries per message, and
            // `is_pinned` scanned the whole pins table each time), and a name looked up once per person per page, not once per row.
            let (mut reacts, pinned_set, mut medias) = {
                let ids: Vec<&str> = rows.iter().map(|m| m.id.as_str()).collect();
                let attach: Vec<&str> = rows.iter().filter(|m| m.kind == "attachment").map(|m| m.id.as_str()).collect();
                (repo::reactions_for(c, &ids).unwrap_or_default(), repo::pinned_among(c, &ids).unwrap_or_default(),
                 repo::media_for_messages(c, &attach).unwrap_or_default())
            };
            // Imported history (Discord): the SERVER's marks of these rows, and the names an unclaimed imported name must not pass for.
            let import_marks = if rows.iter().any(|m| m.content_json.contains("imported_from")) {
                let ids: Vec<&str> = rows.iter().filter(|m| m.content_json.contains("imported_from")).map(|m| m.id.as_str()).collect();
                repo::import_marks_for(c, &ids).unwrap_or_default()
            } else { Default::default() };
            let import_names: Vec<String> = if import_marks.values().any(|mk| mk.claimed_user_id.is_none()) {
                let mut n: Vec<String> = nicks.values().cloned().collect();
                n.extend(repo::all_user_names(c).unwrap_or_default());
                n
            } else { vec![] };
            let side = t1.elapsed().as_micros() as u64 - read;
            let t2 = std::time::Instant::now();
            let names: std::cell::RefCell<std::collections::HashMap<String, Option<String>>> = Default::default();
            let user_name = |u: &str| -> Option<String> { names.borrow_mut().entry(u.to_owned()).or_insert_with(|| repo::user_name(c, u).ok().flatten()).clone() };
            let out = rows.into_iter()
                .enumerate()
                .map(|(idx, m)| {
                    let mut counts: Vec<ReactionFfi> = Vec::new();
                    for (user, emoji) in reacts.remove(&m.id).unwrap_or_default() {
                        let who = user_name(&user).unwrap_or_else(|| if user == me { "You".into() } else { "Unknown".into() });
                        match counts.iter_mut().find(|r| r.emoji == emoji) {
                            Some(r) => { r.count += 1; r.mine |= user == me; r.names.push(who); }
                            None => counts.push(ReactionFfi { emoji, count: 1, mine: user == me, names: vec![who] }),
                        }
                    }
                    let name = |id: &Option<String>| id.as_deref().and_then(|u| nicks.get(u).cloned().or_else(|| user_name(u))
                        .or_else(|| dm_peer.as_ref().filter(|(o, _)| o == u).map(|(_, t)| t.clone()))
                        // Your own name before your profile row is cached: "You", never a stranger's label.
                        .or_else(|| (u == me).then(|| "You".to_owned())));
                    // Imported history: shown under the ORIGINAL author, only on a marked row whose block matches the mark (rules 1-3);
                    // claimed = the Cipherline user, exactly like a row they sent.
                    let imported_view = import_marks.get(&m.id).and_then(|mk| cl_sync::discord_claims::imported_view(&m.content_json, Some(&mk.clone().into()), &import_names));
                    let real_sender = m.author_user_id.clone();
                    let (author_user_id, author_name) = match &imported_view {
                        Some(v) => match &v.claimed_user_id {
                            Some(u) => (Some(u.clone()), name(&Some(u.clone())).or_else(|| Some("Unknown User".into()))),
                            None => (None, Some(v.name.clone())),
                        },
                        None => (m.author_user_id.clone(), name(&m.author_user_id)),
                    };
                    let imported = imported_view.as_ref().map(|v| discord_ffi::imported_ffi(v, real_sender.clone()));
                    let unsaved_at = unsaved.get(&m.id).copied();
                    let pinned = pinned_set.contains(&m.id);
                    let seen = seen_idx == Some(idx);
                    // The stamp costs a hash of the row, so only a caller that holds rows pays it.
                    let stamp = known.map(|_| row_stamp(&m, &counts, pinned, unsaved_at, medias.get(&m.id), author_name.as_deref(), seen, imported.as_ref(), ctx)).unwrap_or(0);
                    if let Some(k) = known {
                        if trusts_stamp(&m.kind, m.reply_to_id.as_deref()) && k.get(m.id.as_str()) == Some(&stamp) {
                            return PageRow { id: m.id, stamp, row: None };
                        }
                    }
                    let reply = m.reply_to_id.as_deref().map(|r| cl_sync::reply::preview(c, &m.conversation_id, r));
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
                    let ret = cl_sync::retention::row_retention(&m.kind, &m.sent_at, &m.order_at, m.saved, unsaved_at, &windows);
                    let (card_style, card) = card_style_ffi::row_card(&m.kind, &m.content_json, card_mode);
                    let row = MessageFfi {
                        card_style,
                        card,
                        saved: ret.saved,
                        save_glyph: ret.explicit && !pinned,
                        pinned,
                        seen,
                        invite_code: (m.kind == "server_invite").then(|| serde_json::from_str::<serde_json::Value>(&m.content_json).ok()
                            .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_owned))
                            .filter(|c| !c.is_empty() && c.len() <= 64 && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))).flatten(),
                        safety: (m.kind == "safety_number").then(|| serde_json::from_str::<serde_json::Value>(&m.content_json).ok()
                            .and_then(|v| cl_sync::safety::parse_card(&v))).flatten()
                            .map(|(user_id, code, device_count)| SafetyCardFfi { code_formatted: cl_crypto::verification::format_contact_code(&code), user_id, code, device_count }),
                        embeds: if m.kind == "text" { m.body_text.as_deref().map(|t| {
                            // The sender's previews ride in the content (`embeds`), validated against the links in the text here.
                            let raw = m.content_json.contains("\"embeds\"").then(|| serde_json::from_str::<serde_json::Value>(&m.content_json).ok()).flatten();
                            cl_sync::embeds::row_embeds(t, raw.as_ref().and_then(|v| v.get("embeds")), &auto_mode, show_embeds).into_iter().map(embed_ffi).collect()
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
                        author_name,
                        // A reply to an imported message names the ORIGINAL author, like the header (one rule for both).
                        reply_to_author: reply.as_ref().filter(|r| r.state == "ok").and_then(|r| {
                            r.target_id.as_deref().and_then(|t| repo::message(c, t).ok().flatten()).and_then(|t| self.engine.imported_author_name_on(c, &t, &nicks))
                                .or_else(|| name(&r.author_user_id))
                        }),
                        reply_to_snippet: reply.as_ref().filter(|r| r.state == "ok").map(|r| r.snippet.clone()),
                        reply_to_target_id: reply.as_ref().and_then(|r| r.target_id.clone()),
                        reply_to_state: reply.as_ref().map(|r| r.state.to_owned()).unwrap_or_default(),
                        // The importer owns the rows they imported (Delete); a claimant owns the rows they claimed.
                        is_mine: real_sender.as_deref() == Some(me.as_str()) || author_user_id.as_deref() == Some(me.as_str()),
                        edited: m.edited_at.is_some(),
                        id: m.id.clone(),
                        conversation_id: m.conversation_id,
                        author_key: match &imported { Some(i) => format!("import:{}", i.author_ref), None => author_user_id.clone().unwrap_or_default() },
                        shown_at: imported.as_ref().map(|i| i.original_ts.clone()).unwrap_or_else(|| m.order_at.clone()),
                        imported,
                        author_user_id,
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
                    };
                    PageRow { id: m.id, stamp, row: Some(row) }
                })
                .collect::<Vec<PageRow>>();
            let timing = PageTiming { pre, read, side, shape: t2.elapsed().as_micros() as u64 };
            (out, timing)
        })
    }
}

#[uniffi::export]
impl ClEngine {
    /// The same page as [`messages`], but a row the caller already holds unchanged (same id, same stamp in `known`) is not shaped or
    /// returned: `stamps` lists the whole page in order, `rows` only what is new or changed. Keep the (id, stamp) with each row you store.
    pub fn messages_delta(&self, conversation_id: String, before_order_at: Option<String>, limit: u32, known: Vec<MessageStampFfi>) -> MessagePageFfi {
        let k: HashMap<&str, u64> = known.iter().map(|s| (s.id.as_str(), s.stamp)).collect();
        let (page, t) = self.shape_page(&conversation_id, before_order_at.as_deref(), limit, Some(&k));
        MessagePageFfi {
            timing_us: vec![t.pre, t.read, t.side, t.shape],
            stamps: page.iter().map(|r| MessageStampFfi { id: r.id.clone(), stamp: r.stamp }).collect(),
            rows: page.into_iter().filter_map(|r| r.row).collect(),
        }
    }
}
