//! Server-channel member-event rows (desktop `utils/systemMessages.ts` + shared
//! `system-messages.ts`): "X joined the server." / left / "was kicked by Y" / "was banned by Y".
//!
//! The server stores ids only; the row keeps ids and the text is built at read time from the
//! CURRENT name, so a rename shows through. An unknown / deleted user reads "A former member".
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};

pub const FORMER_MEMBER_NAME: &str = "A former member";
pub const A_MODERATOR_NAME: &str = "a moderator";
pub const MEMBER_EVENT_KIND: &str = "member_event";

pub fn is_event(v: &str) -> bool {
    matches!(v, "member_join" | "member_leave" | "member_kick" | "member_ban")
}

/// Id prefix of a non-persisted line built from the legacy `channel:system_event`.
pub const EPHEMERAL_PREFIX: &str = "legacy-sys:";
/// A persisted row and an ephemeral line for the same (event, subject) this close are one occurrence.
pub const DEDUPE_WINDOW_MS: i64 = 5_000;

pub fn same_occurrence(a: &Value, a_ms: i64, b: &Value, b_ms: i64) -> bool {
    let g = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    g(a, "event").is_some() && g(a, "event") == g(b, "event") && g(a, "subject_user_id") == g(b, "subject_user_id")
        && (a_ms - b_ms).abs() <= DEDUPE_WINDOW_MS
}

/// `systemMessageText`.
pub fn text(event: &str, subject: Option<&str>, actor: Option<&str>) -> Option<String> {
    let nz = |n: Option<&str>, d: &'static str| n.filter(|s| !s.trim().is_empty()).unwrap_or(d).to_owned();
    let s = nz(subject, FORMER_MEMBER_NAME);
    let a = nz(actor, A_MODERATOR_NAME);
    Some(match event {
        "member_join" => format!("{s} joined the server."),
        "member_leave" => format!("{s} left the server."),
        "member_kick" => format!("{s} was kicked by {a}."),
        "member_ban" => format!("{s} was banned by {a}."),
        _ => return None,
    })
}

/// A history row (`include_system=1`) or a live `channel:system_message` payload → the local
/// content JSON. None when malformed (unknown event from a newer server, no id, bad time).
pub fn content_from_wire(v: &Value) -> Option<Value> {
    let event = v.get("system_event")?.as_str().filter(|e| is_event(e))?;
    let id = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    Some(json!({
        "type": "system", "kind": MEMBER_EVENT_KIND, "event": event,
        "subject_user_id": id("system_subject_user_id"), "actor_user_id": id("system_actor_user_id"),
    }))
}

/// Resolve a stored system row's content to its line. `name_of` = current username by id.
/// Legacy `type:'system'` text rows (a plain `text` field) show that text as is.
pub fn line(content: &Value, name_of: impl Fn(&str) -> Option<String>) -> Option<String> {
    if content.get("kind").and_then(Value::as_str) == Some(MEMBER_EVENT_KIND) {
        let event = content.get("event")?.as_str()?;
        let n = |k: &str| content.get(k).and_then(Value::as_str).and_then(|u| name_of(u));
        return text(event, n("subject_user_id").as_deref(), n("actor_user_id").as_deref());
    }
    content.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).map(str::to_owned)
}

/// join / leave icon tint for the pill: "join" | "leave" | "none".
pub fn tint(content: &Value) -> &'static str {
    match content.get("event").and_then(Value::as_str) {
        Some("member_join") => "join",
        Some("member_leave") | Some("member_kick") | Some("member_ban") => "leave",
        _ => "none",
    }
}

impl Engine {
    /// File a system row (history `include_system=1` or a live `channel:system_message`).
    /// Idempotent by server id; a row this device already removed "from my view" stays gone.
    pub(crate) fn store_system_row(&self, channel_id: &str, id: &str, created_at: &str, wire: &Value) -> bool {
        // Server system rows never use the placeholder / local-line id namespaces.
        if id.starts_with("ph:") || id.starts_with("legacy-sys:") { return false; }
        let Some(content) = content_from_wire(wire) else { return false };
        let order = cl_crypto::time::parse_iso_ms(created_at).map(cl_crypto::time::to_iso);
        let Some(order) = order else { return false };
        let ok = self.with_store(|s| -> cl_store::Result<bool> {
            let c = s.conn();
            if repo::is_purged(c, channel_id, id)? { return Ok(false); }
            repo::insert_message(c, &repo::Message {
                id: id.to_owned(), conversation_id: channel_id.to_owned(), author_user_id: None, author_device_id: None,
                kind: "system".into(), content_json: content.to_string(), body_text: None,
                sent_at: order.clone(), order_at: order, status: "received".into(), edited_at: None, deleted: false,
                placeholder: false, saved: false, reply_to_id: None,
            })
        }).unwrap_or(false);
        if ok { self.drop_shadowed_ephemeral(channel_id, &content, created_at); }
        ok
    }

    /// A persisted member-event row supersedes every ephemeral line of the same occurrence
    /// (event + subject within +-5 s): desktop `dropShadowedEphemeralRows`.
    fn drop_shadowed_ephemeral(&self, channel_id: &str, content: &Value, created_at: &str) {
        let Some(at) = cl_crypto::time::parse_iso_ms(created_at) else { return };
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let mut st = c.prepare("SELECT id, content_json, sent_at FROM messages WHERE conversation_id = ?1 AND kind = 'system' AND id LIKE 'legacy-sys:%'")?;
            let rows = st.query_map([channel_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
            for (id, cj, sent) in rows {
                let Ok(v) = serde_json::from_str::<Value>(&cj) else { continue };
                let t = cl_crypto::time::parse_iso_ms(&sent).unwrap_or(i64::MIN / 2);
                if same_occurrence(&v, t, content, at) { c.execute("DELETE FROM messages WHERE id = ?1", [&id])?; }
            }
            Ok(())
        });
    }

    /// The LEGACY ephemeral `channel:system_event` (ids only; the API keeps sending it, and while
    /// its row-write flag is off it is the ONLY signal). A local line, no unread count, no sound;
    /// dropped when the persisted row of the same occurrence is (or already was) present.
    pub(crate) fn on_legacy_system_event(&self, data: &Value) {
        let st = |k: &str| data.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
        let (Some(cid), Some(subject), Some(event), Some(at)) = (st("channel_id"), st("user_id"), st("event_type"), st("created_at")) else { return };
        if !is_event(event) { return; }
        let Some(ms) = cl_crypto::time::parse_iso_ms(at) else { return };
        let content = json!({ "type": "system", "kind": MEMBER_EVENT_KIND, "event": event, "subject_user_id": subject, "actor_user_id": st("actor_id") });
        let id = format!("{EPHEMERAL_PREFIX}{event}:{subject}:{ms}");
        let order = cl_crypto::time::to_iso(ms);
        let added = self.with_store(|s| -> cl_store::Result<bool> {
            let c = s.conn();
            let mut shadowed = false;
            let mut q = c.prepare("SELECT content_json, sent_at FROM messages WHERE conversation_id = ?1 AND kind = 'system' AND id NOT LIKE 'legacy-sys:%'")?;
            for r in q.query_map([cid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
                let (cj, sent) = r?;
                let (Ok(v), Some(t)) = (serde_json::from_str::<Value>(&cj), cl_crypto::time::parse_iso_ms(&sent)) else { continue };
                if same_occurrence(&v, t, &content, ms) { shadowed = true; break; }
            }
            if shadowed { return Ok(false); }
            repo::insert_message(c, &repo::Message {
                id, conversation_id: cid.to_owned(), author_user_id: None, author_device_id: None,
                kind: "system".into(), content_json: content.to_string(), body_text: None,
                sent_at: order.clone(), order_at: order, status: "received".into(), edited_at: None, deleted: false,
                placeholder: false, saved: false, reply_to_id: None,
            })
        }).unwrap_or(false);
        if added { self.emit(EngineEvent::MessagesChanged(vec![cid.to_owned()])); }
    }

    /// Ephemeral lines live for one run, as on desktop (cleared at start).
    pub(crate) fn purge_ephemeral_rows(&self) {
        let _ = self.with_store(|s| s.conn().execute("DELETE FROM messages WHERE id LIKE 'legacy-sys:%'", []));
    }

    /// A live `channel:system_message` event.
    pub(crate) fn on_system_message_event(&self, data: &Value) {
        let st = |k: &str| data.get(k).and_then(Value::as_str);
        if let (Some(cid), Some(id), Some(at)) = (st("channel_id"), st("message_id"), st("created_at")) {
            if self.store_system_row(cid, id, at, data) {
                // Desktop `decideChannelSystemRow`: a member event that is not about / by the viewer counts as unread (never a mention,
                // no sound) when the channel's level is All; the server's own count (include_system=1) says the same.
                let me = self.user_id().unwrap_or_default();
                let mine = ["system_subject_user_id", "system_actor_user_id"].iter().any(|k| st(k) == Some(me.as_str()));
                if !mine {
                    if let Some(sid) = st("server_id").map(str::to_owned).or_else(|| self.server_of_channel(cid)) {
                        if self.channel_notif_mode(&sid, cid) == crate::server_ext::NotifMode::All { self.bump_channel_unread(&sid, cid, 1); }
                    }
                }
                self.emit(EngineEvent::MessagesChanged(vec![cid.to_owned()]));
            }
        }
    }

    /// "Remove from my view": this device only; the server row (and other devices) stay.
    pub fn remove_system_row(&self, id: &str) -> crate::Result<()> {
        let Some(m) = self.with_store(|s| repo::message(s.conn(), id))? else { return Ok(()) };
        if m.kind != "system" { return Ok(()); }
        self.with_store(|s| -> cl_store::Result<()> {
            repo::mark_purged(s.conn(), &m.conversation_id, id)?;
            repo::purge_message(s.conn(), id)
        })?;
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id]));
        Ok(())
    }

    /// How a system row is deleted (desktop `systemRowDeleteMode`): `server` = a persisted
    /// member-event row, deleted for everyone by someone with MANAGE_MESSAGES; `local` = a
    /// client-only line (legacy push / group text), hidden from this device's view only;
    /// `none` = nothing to offer (a member without MANAGE_MESSAGES on a stored row).
    pub fn system_row_delete_mode(&self, id: &str) -> &'static str {
        let Ok(Some(m)) = self.with_store(|s| repo::message(s.conn(), id)) else { return "none" };
        if m.kind != "system" { return "none"; }
        let v: Value = serde_json::from_str(&m.content_json).unwrap_or(Value::Null);
        if v.get("kind").and_then(Value::as_str) == Some(MEMBER_EVENT_KIND) {
            if id.starts_with(EPHEMERAL_PREFIX) { return "local"; }
            return if self.server_of_channel(&m.conversation_id).is_some() && self.composer_gates(&m.conversation_id).can_manage_messages { "server" } else { "none" };
        }
        if v.get("kind").is_none() && v.get("text").and_then(Value::as_str).is_some_and(|t| !t.is_empty()) { "local" } else { "none" }
    }

    /// Delete a system row by its mode: `server` sends the ordinary `delete` action (the server
    /// demands MANAGE_MESSAGES and removes the row for everyone); `local` hides it here.
    pub fn delete_system_row(&self, id: &str) -> crate::Result<()> {
        match self.system_row_delete_mode(id) {
            "local" => self.remove_system_row(id),
            "server" => {
                let m = self.with_store(|s| repo::message(s.conn(), id))?.ok_or_else(|| crate::SyncError::State("no such message".into()))?;
                self.with_store(|s| repo::purge_message(s.conn(), id))?;
                self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
                self.queue_control(&m.conversation_id, json!({ "type": "delete", "target_id": id }))
            }
            _ => Err(crate::SyncError::State("You can't delete this message.".into())),
        }
    }

    /// The line for a `system` message row (current names from the local user table).
    pub fn system_row_line(&self, content_json: &str) -> Option<String> {
        self.with_store(|s| system_row_line_on(s.conn(), content_json))
    }
}

/// [`Engine::system_row_line`] on an already-held store connection. The FFI builds a whole
/// thread inside ONE `with_store` closure, so it must use this: calling `system_row_line` there
/// locks the (non-reentrant) store mutex a second time and hangs the app on any thread that
/// contains a member-event row.
pub fn system_row_line_on(c: &cl_store::rusqlite::Connection, content_json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(content_json).ok()?;
    line(&v, |u| repo::user_name(c, u).ok().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_resolves_names_from_a_held_connection() {
        let mut conn = cl_store::rusqlite::Connection::open_in_memory().unwrap();
        cl_store::migrations::migrate(&mut conn).unwrap();
        repo::upsert_user(&conn, "u1", Some("Ann"), None).unwrap();
        let c = json!({ "type": "system", "kind": MEMBER_EVENT_KIND, "event": "member_join", "subject_user_id": "u1" }).to_string();
        assert_eq!(system_row_line_on(&conn, &c).as_deref(), Some("Ann joined the server."));
    }

    #[test]
    fn wording_matches_desktop() {
        assert_eq!(text("member_join", Some("Ann"), None).unwrap(), "Ann joined the server.");
        assert_eq!(text("member_leave", Some("Ann"), None).unwrap(), "Ann left the server.");
        assert_eq!(text("member_kick", Some("Ann"), Some("Bob")).unwrap(), "Ann was kicked by Bob.");
        assert_eq!(text("member_ban", None, None).unwrap(), "A former member was banned by a moderator.");
        assert_eq!(text("member_ban", Some("  "), Some("")).unwrap(), "A former member was banned by a moderator.");
        assert!(text("member_nope", None, None).is_none());
    }

    #[test]
    fn wire_rows_validate() {
        let ok = content_from_wire(&json!({"system_event":"member_kick","system_subject_user_id":"u1","system_actor_user_id":"u2"})).unwrap();
        assert_eq!(ok["type"], "system");
        assert_eq!(ok["subject_user_id"], "u1");
        assert!(content_from_wire(&json!({"system_event":"member_dance"})).is_none());
        assert!(content_from_wire(&json!({})).is_none());
        let nulls = content_from_wire(&json!({"system_event":"member_leave","system_subject_user_id":null})).unwrap();
        assert!(nulls["subject_user_id"].is_null());
    }

    #[test]
    fn line_resolves_current_names_and_falls_back() {
        let c = content_from_wire(&json!({"system_event":"member_ban","system_subject_user_id":"u1","system_actor_user_id":"u2"})).unwrap();
        let names = |id: &str| (id == "u1").then(|| "Ann".to_string());
        assert_eq!(line(&c, names).unwrap(), "Ann was banned by a moderator.");
    }

    #[test]
    fn dedupe_window_is_five_seconds_per_event_and_subject() {
        let a = json!({"event":"member_join","subject_user_id":"u1"});
        let same = json!({"event":"member_join","subject_user_id":"u1"});
        assert!(same_occurrence(&a, 1_000, &same, 6_000));
        assert!(!same_occurrence(&a, 1_000, &same, 6_001));
        assert!(!same_occurrence(&a, 1_000, &json!({"event":"member_leave","subject_user_id":"u1"}), 1_000));
        assert!(!same_occurrence(&a, 1_000, &json!({"event":"member_join","subject_user_id":"u2"}), 1_000));
    }

    #[test]
    fn legacy_text_row_and_tint() {
        let legacy = json!({"type":"system","text":"Ann joined"});
        assert_eq!(line(&legacy, |_| None).unwrap(), "Ann joined");
        assert_eq!(line(&json!({"type":"system","text":" "}), |_| None), None);
        assert_eq!(tint(&json!({"event":"member_join"})), "join");
        assert_eq!(tint(&json!({"event":"member_ban"})), "leave");
        assert_eq!(tint(&legacy), "none");
    }
}
