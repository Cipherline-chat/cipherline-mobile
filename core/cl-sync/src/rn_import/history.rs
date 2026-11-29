//! Phase H: history and settings, best effort. Reads the RN SQLCipher database READ-ONLY and
//! writes the native one in batches; every write is idempotent so a retry after a crash simply
//! walks the same rows again.
use std::collections::HashMap;

use cl_store::repo::{self, Message, OutboxItem};
use cl_store::rusqlite::{params, Connection, OptionalExtension};
use cl_store::{own, Store};

use super::mmkv::Mmkv;
use super::{now_ms, RnKeys, RnPaths};

const BATCH: i64 = 500;

pub(crate) fn kv_instance(user_id: &str) -> String {
    format!("cl-kv-{user_id}")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryStats {
    pub conversations: u32,
    pub messages: u32,
    pub channel_messages: u32,
    pub skipped_messages: u32,
    pub reactions: u32,
    pub pins: u32,
    pub media: u32,
    pub users: u32,
    pub settings: u32,
    pub warnings: Vec<String>,
}

type Fail = (HistoryStats, String);

fn rn_err(e: cl_store::rusqlite::Error) -> String {
    format!("RN database: {e}")
}

pub(crate) fn import(store: &mut Store, paths: &RnPaths, keys: &RnKeys, uid: &str) -> Result<HistoryStats, Fail> {
    let mut st = HistoryStats::default();
    // Settings come from MMKV and are independent of the DB: a missing DB is "no history", not a failure.
    import_settings(store, paths, keys, uid, &mut st);

    let db = paths.db_file(uid);
    if !db.is_file() {
        return Ok(st);
    }
    let rn = Store::open_foreign_readonly(&db, &keys.db_passphrase).map_err(|e| (st.clone(), format!("RN database could not be opened: {e}")))?;
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut run = |st: &mut HistoryStats, ids: &mut HashMap<String, String>| -> Result<(), String> {
        users(store, &rn, st).map_err(|e| format!("users: {e}"))?;
        conversations(store, &rn, st).map_err(|e| format!("conversations: {e}"))?;
        messages(store, &rn, uid, st, ids).map_err(|e| format!("messages: {e}"))?;
        channel_messages(store, &rn, uid, st, ids).map_err(|e| format!("channel messages: {e}"))?;
        reactions(store, &rn, st, ids).map_err(|e| format!("reactions: {e}"))?;
        pins(store, &rn, st, ids).map_err(|e| format!("pins: {e}"))?;
        media(store, &rn, st, ids).map_err(|e| format!("attachments: {e}"))?;
        Ok(())
    };
    match run(&mut st, &mut ids) {
        Ok(()) => Ok(st),
        Err(msg) => Err((st, msg)),
    }
}

fn s(r: &cl_store::rusqlite::Row<'_>, i: usize) -> cl_store::rusqlite::Result<Option<String>> {
    r.get(i)
}

fn users(store: &mut Store, rn: &Connection, st: &mut HistoryStats) -> Result<(), String> {
    let mut q = rn.prepare("SELECT user_id, username, display_name, avatar_attachment_id FROM users").map_err(rn_err)?;
    let rows: Vec<_> = q.query_map([], |r| Ok((r.get::<_, String>(0)?, s(r, 1)?, s(r, 2)?, s(r, 3)?))).map_err(rn_err)?.collect::<Result<_, _>>().map_err(rn_err)?;
    store
        .tx(|c| {
            for (id, username, display, avatar) in &rows {
                repo::upsert_user(c, id, username.as_deref(), display.as_deref())?;
                if avatar.is_some() {
                    repo::set_user_avatar(c, id, avatar.as_deref())?;
                }
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    st.users = rows.len() as u32;
    Ok(())
}

fn conversations(store: &mut Store, rn: &Connection, st: &mut HistoryStats) -> Result<(), String> {
    let mut q = rn
        .prepare("SELECT conversation_id, type, title, other_user_id, created_at, last_message_at, last_read_at, hidden_at FROM conversations WHERE left_at IS NULL")
        .map_err(rn_err)?;
    #[allow(clippy::type_complexity)]
    let rows: Vec<(String, String, Option<String>, Option<String>, String, Option<String>, Option<String>, Option<String>)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, s(r, 2)?, s(r, 3)?, r.get(4)?, s(r, 5)?, s(r, 6)?, s(r, 7)?)))
        .map_err(rn_err)?
        .collect::<Result<_, _>>()
        .map_err(rn_err)?;
    store
        .tx(|c| {
            for (id, kind, title, other, created, last_msg, last_read, hidden) in &rows {
                repo::upsert_conversation(c, &repo::Conversation { id: id.clone(), kind: kind.clone(), title: title.clone(), other_user_id: other.clone(), created_at: created.clone(), last_order_at: last_msg.clone(), hidden_at: None })?;
                // Unread boundary: what RN had read; when it never recorded one, count nothing as unread.
                let read = last_read.clone().or_else(|| last_msg.clone());
                c.execute("UPDATE conversations SET read_at = COALESCE(read_at, ?2), last_order_at = COALESCE(last_order_at, ?3) WHERE id = ?1", params![id, read, last_msg])?;
                if hidden.is_some() {
                    repo::set_hidden(c, id, hidden.as_deref())?;
                }
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    st.conversations = rows.len() as u32;
    Ok(())
}

struct RnMsg {
    rid: i64,
    message_id: String,
    conversation_id: String,
    author: Option<String>,
    device: Option<String>,
    kind: String,
    content_json: String,
    body: Option<String>,
    reply_to: Option<String>,
    sent_at: String,
    order_at: Option<String>,
    edited_at: Option<String>,
    deleted_at: Option<String>,
    status: String,
    client_msg_id: Option<String>,
}

fn messages(store: &mut Store, rn: &Connection, uid: &str, st: &mut HistoryStats, ids: &mut HashMap<String, String>) -> Result<(), String> {
    let mut last = 0i64;
    // Conversations RN left are not imported, so neither are their messages.
    let mut q = rn
        .prepare(
            "SELECT m.rowid, m.message_id, m.conversation_id, m.author_user_id, m.author_device_id, m.kind, m.content_json, m.body_text, m.reply_to_id,
                    m.sent_at, COALESCE(m.order_at, m.received_at, m.sent_at), m.edited_at, m.deleted_at, m.status, m.client_msg_id
             FROM messages m JOIN conversations c ON c.conversation_id = m.conversation_id AND c.left_at IS NULL
             WHERE m.rowid > ?1 ORDER BY m.rowid LIMIT ?2",
        )
        .map_err(rn_err)?;
    loop {
        let batch: Vec<RnMsg> = q
            .query_map(params![last, BATCH], |r| {
                Ok(RnMsg {
                    rid: r.get(0)?, message_id: r.get(1)?, conversation_id: r.get(2)?, author: s(r, 3)?, device: s(r, 4)?, kind: r.get(5)?, content_json: r.get(6)?,
                    body: s(r, 7)?, reply_to: s(r, 8)?, sent_at: r.get(9)?, order_at: s(r, 10)?, edited_at: s(r, 11)?, deleted_at: s(r, 12)?, status: r.get(13)?, client_msg_id: s(r, 14)?,
                })
            })
            .map_err(rn_err)?
            .collect::<Result<_, _>>()
            .map_err(rn_err)?;
        if batch.is_empty() {
            break;
        }
        last = batch.last().map_or(last, |m| m.rid);
        let now = now_ms();
        let (wrote, skipped) = store
            .tx(|c| {
                let (mut wrote, mut skipped) = (0u32, 0u32);
                for m in &batch {
                    let id = m.client_msg_id.clone().filter(|v| !v.is_empty()).unwrap_or_else(|| m.message_id.clone());
                    ids.insert(m.message_id.clone(), id.clone());
                    let mine = m.author.as_deref() == Some(uid);
                    let placeholder = m.kind == "__placeholder";
                    let status = match (mine, m.status.as_str()) {
                        (true, "pending") => "pending",
                        (true, "failed") => "failed",
                        (true, _) => "sent",
                        (false, _) => "received",
                    };
                    let order = m.order_at.clone().unwrap_or_else(|| m.sent_at.clone());
                    let row = Message {
                        id: id.clone(), conversation_id: m.conversation_id.clone(), author_user_id: m.author.clone(), author_device_id: m.device.clone(),
                        kind: if placeholder { "placeholder".into() } else { m.kind.clone() },
                        content_json: if placeholder { r#"{"type":"placeholder","reason":"imported"}"#.into() } else { m.content_json.clone() },
                        body_text: m.body.clone(), sent_at: m.sent_at.clone(), order_at: order, status: status.into(),
                        edited_at: m.edited_at.clone(), deleted: m.deleted_at.is_some(), placeholder, saved: false, reply_to_id: m.reply_to.clone(),
                    };
                    if repo::insert_message(c, &row)? {
                        wrote += 1;
                    } else {
                        skipped += 1;
                    }
                    if mine && status == "pending" {
                        repo::outbox_put(c, &OutboxItem { id, conversation_id: m.conversation_id.clone(), content_json: m.content_json.clone(), sent_at: m.sent_at.clone(), attempts: 0 }, now)?;
                    }
                }
                Ok((wrote, skipped))
            })
            .map_err(|e| e.to_string())?;
        st.messages += wrote;
        st.skipped_messages += skipped;
    }
    Ok(())
}

fn channel_messages(store: &mut Store, rn: &Connection, uid: &str, st: &mut HistoryStats, ids: &mut HashMap<String, String>) -> Result<(), String> {
    let exists: Option<i64> = rn.query_row("SELECT 1 FROM sqlite_master WHERE name = 'channel_messages'", [], |r| r.get(0)).optional().map_err(rn_err)?;
    if exists.is_none() {
        return Ok(());
    }
    let mut last = 0i64;
    let mut q = rn
        .prepare(
            "SELECT rowid, message_id, channel_id, author_user_id, sender_device_id, kind, content_json, body_text, reply_to_id, created_at, edited_at, deleted_at, status, client_msg_id, signature_ok
             FROM channel_messages WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
        )
        .map_err(rn_err)?;
    loop {
        #[allow(clippy::type_complexity)]
        let batch: Vec<(i64, RnMsg, i64)> = q
            .query_map(params![last, BATCH], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    RnMsg {
                        rid: r.get(0)?, message_id: r.get(1)?, conversation_id: r.get(2)?, author: s(r, 3)?, device: s(r, 4)?, kind: r.get(5)?, content_json: r.get(6)?,
                        body: s(r, 7)?, reply_to: s(r, 8)?, sent_at: r.get(9)?, order_at: Some(r.get(9)?), edited_at: s(r, 10)?, deleted_at: s(r, 11)?, status: r.get(12)?, client_msg_id: s(r, 13)?,
                    },
                    r.get::<_, i64>(14)?,
                ))
            })
            .map_err(rn_err)?
            .collect::<Result<_, _>>()
            .map_err(rn_err)?;
        if batch.is_empty() {
            break;
        }
        last = batch.last().map_or(last, |m| m.0);
        let (wrote, skipped) = store
            .tx(|c| {
                let (mut wrote, mut skipped) = (0u32, 0u32);
                for (_, m, sig_ok) in &batch {
                    let id = m.client_msg_id.clone().filter(|v| !v.is_empty()).unwrap_or_else(|| m.message_id.clone());
                    ids.insert(m.message_id.clone(), id.clone());
                    if *sig_ok == 0 {
                        skipped += 1;
                        continue;
                    }
                    let mine = m.author.as_deref() == Some(uid);
                    let row = Message {
                        id: id.clone(), conversation_id: m.conversation_id.clone(), author_user_id: m.author.clone(), author_device_id: m.device.clone(),
                        kind: m.kind.clone(), content_json: m.content_json.clone(), body_text: m.body.clone(), sent_at: m.sent_at.clone(), order_at: m.sent_at.clone(),
                        status: if mine { "sent" } else { "received" }.into(), edited_at: m.edited_at.clone(), deleted: m.deleted_at.is_some(), placeholder: false, saved: false, reply_to_id: m.reply_to.clone(),
                    };
                    if repo::insert_message(c, &row)? {
                        repo::set_server_id(c, &id, &m.message_id)?;
                        wrote += 1;
                    } else {
                        skipped += 1;
                    }
                }
                Ok((wrote, skipped))
            })
            .map_err(|e| e.to_string())?;
        st.channel_messages += wrote;
        st.skipped_messages += skipped;
    }
    Ok(())
}

fn reactions(store: &mut Store, rn: &Connection, st: &mut HistoryStats, ids: &HashMap<String, String>) -> Result<(), String> {
    let mut q = rn.prepare("SELECT message_id, user_id, emoji FROM reactions").map_err(rn_err)?;
    let rows: Vec<(String, String, String)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(rn_err)?.collect::<Result<_, _>>().map_err(rn_err)?;
    let n = store
        .tx(|c| {
            let mut n = 0u32;
            for (mid, uid, emoji) in &rows {
                if let Some(native) = ids.get(mid) {
                    repo::set_reaction(c, native, uid, emoji, true)?;
                    n += 1;
                }
            }
            Ok(n)
        })
        .map_err(|e| e.to_string())?;
    st.reactions = n;
    Ok(())
}

fn pins(store: &mut Store, rn: &Connection, st: &mut HistoryStats, ids: &HashMap<String, String>) -> Result<(), String> {
    let mut q = rn.prepare("SELECT kind, target_id, message_id, pinned_at_ms, removed FROM pins").map_err(rn_err)?;
    let rows: Vec<(String, String, String, i64, i64)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map_err(rn_err)?.collect::<Result<_, _>>().map_err(rn_err)?;
    let n = store
        .tx(|c| {
            let mut n = 0u32;
            for (kind, target, mid, at, removed) in &rows {
                let mid = ids.get(mid).cloned().unwrap_or_else(|| mid.clone());
                if kind == "server_save" {
                    own::channel_save_put(c, target, &mid, *removed == 0, *at)?;
                } else {
                    own::pin_put(c, target, &mid, *removed == 0, *at)?;
                }
                n += 1;
            }
            Ok(n)
        })
        .map_err(|e| e.to_string())?;
    st.pins = n;
    Ok(())
}

fn media(store: &mut Store, rn: &Connection, st: &mut HistoryStats, ids: &HashMap<String, String>) -> Result<(), String> {
    let mut q = rn
        .prepare("SELECT attachment_id, message_id, COALESCE(conversation_id, channel_id), COALESCE(mime, 'application/octet-stream'), byte_size FROM attachments WHERE message_id IS NOT NULL AND removed_at IS NULL")
        .map_err(rn_err)?;
    let rows: Vec<(String, String, Option<String>, String, i64)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, s(r, 2)?, r.get(3)?, r.get(4)?))).map_err(rn_err)?.collect::<Result<_, _>>().map_err(rn_err)?;
    let n = store
        .tx(|c| {
            let mut n = 0u32;
            for (aid, mid, conv, mime, size) in &rows {
                let (Some(native), Some(conv)) = (ids.get(mid), conv) else { continue };
                repo::ensure_media(c, &repo::Media { attachment_id: aid.clone(), message_id: native.clone(), conversation_id: conv.clone(), mime: mime.clone(), byte_size: *size, state: "remote".into(), width: None, height: None, error: None })?;
                n += 1;
            }
            Ok(n)
        })
        .map_err(|e| e.to_string())?;
    st.media = n;
    Ok(())
}

fn import_settings(store: &mut Store, paths: &RnPaths, keys: &RnKeys, uid: &str, st: &mut HistoryStats) {
    let Ok(kv) = Mmkv::open(&paths.mmkv_dir, &kv_instance(uid), &keys.kv_mmkv) else {
        st.warnings.push("settings store unreadable; settings left at defaults".into());
        return;
    };
    let mut set = |k: &str, v: &str| {
        if store.tx(|c| repo::meta_set(c, &format!("setting:{k}"), v)).is_ok() {
            st.settings += 1;
        }
    };
    if let Some(raw) = kv.get_string("settings.privacy") {
        if let Ok(v) = cl_crypto::js_json::parse(&raw).ok_or(()) {
            if let Some(b) = v.get("screenCaptureProtection").and_then(|b| b.as_bool()) {
                set("privacy.screen_capture_protection", if b { "true" } else { "false" });
            }
        }
    }
}
