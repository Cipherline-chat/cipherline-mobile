//! The quoted original above a reply (desktop: the box over a reply bubble, click = jump).
//!
//! A reply carries only `reply_to_id`, whatever id the REPLIER's client held for the original:
//! a local row id, a channel row's server id (desktop replies to a channel message by it), or a
//! `client_msg_id`. `resolve` finds the row under any of them; `preview` is what the quote shows.

use cl_store::repo::{self, Message};
use cl_store::rusqlite::Connection;
use serde_json::Value;

/// What the quote above a reply says about the original.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyPreview {
    /// The local row id to scroll to (None = the original is not on this device).
    pub target_id: Option<String>,
    pub author_user_id: Option<String>,
    /// One short line: the text, or "Photo" / "GIF" / … for non-text.
    pub snippet: String,
    /// `ok` | `deleted` | `missing` (never synced, purged by retention, or not yet loaded).
    pub state: &'static str,
}

/// Longest quote (characters) — the UI clamps to a line anyway.
pub const SNIPPET_MAX: usize = 160;

pub fn preview(c: &Connection, conversation_id: &str, reply_to_id: &str) -> ReplyPreview {
    match repo::resolve_reply_target(c, conversation_id, reply_to_id).ok().flatten() {
        None => ReplyPreview { target_id: None, author_user_id: None, snippet: String::new(), state: "missing" },
        Some(m) if m.deleted => ReplyPreview { target_id: Some(m.id), author_user_id: m.author_user_id, snippet: String::new(), state: "deleted" },
        Some(m) => ReplyPreview { snippet: snippet_of(&m), author_user_id: m.author_user_id.clone(), target_id: Some(m.id), state: "ok" },
    }
}

/// The one-line text for a message: its text as displayed (mention tokens read as "@Name"),
/// else a label for what it is.
pub fn snippet_of(m: &Message) -> String {
    if m.placeholder { return "Original message".into(); }
    let v: Value = serde_json::from_str(&m.content_json).unwrap_or(Value::Null);
    let text = m.body_text.as_deref().filter(|t| !t.trim().is_empty());
    if m.kind == "text" { if let Some(p) = crate::stickers::preview_text(&m.content_json) { return p; } }
    match m.kind.as_str() {
        "attachment" => {
            let name = v.get("filename").and_then(Value::as_str).map(crate::media::sanitize_filename).unwrap_or_default();
            let mime = v.get("mime").and_then(Value::as_str).unwrap_or("");
            use crate::preview::FileKind::*;
            match crate::preview::classify(mime, &name) {
                Image => "Photo".into(),
                Gif => "GIF".into(),
                Video => "Video".into(),
                Audio => "Audio".into(),
                _ if !name.is_empty() => clip(&name),
                _ => "Attachment".into(),
            }
        }
        "klipy_gif" => "GIF".into(),
        "server_invite" => "Server invite".into(),
        "pro_gift" => "Gift".into(),
        "call_key" => "Call".into(),
        "system" => "System message".into(),
        _ => match text {
            Some(t) => clip(&crate::format::plain::to_plain_text(t)),
            None => "Original message".into(),
        },
    }
}

/// Collapse whitespace/newlines to single spaces and cut at SNIPPET_MAX characters.
fn clip(s: &str) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= SNIPPET_MAX { return flat; }
    let mut out: String = flat.chars().take(SNIPPET_MAX).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cl_store::Store;

    fn row(id: &str, conv: &str, kind: &str, content: Value, body: Option<&str>) -> Message {
        Message {
            id: id.into(), conversation_id: conv.into(), author_user_id: Some("u1".into()), author_device_id: Some("d1".into()),
            kind: kind.into(), content_json: content.to_string(), body_text: body.map(str::to_owned),
            sent_at: "2026-11-01T00:00:00.000Z".into(), order_at: "2026-11-01T00:00:00.000Z".into(), status: "received".into(),
            edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }
    }

    fn store() -> Store {
        let s = Store::open_in_memory(&[7; 32]).unwrap();
        repo::ensure_conversation(s.conn(), "c1", "2026-11-01T00:00:00.000Z").unwrap();
        repo::ensure_conversation(s.conn(), "c2", "2026-11-01T00:00:00.000Z").unwrap();
        s
    }

    #[test]
    fn resolves_by_local_id() {
        let s = store();
        repo::insert_message(s.conn(), &row("m1", "c1", "text", serde_json::json!({"type":"text","text":"hello there","client_msg_id":"m1"}), Some("hello there"))).unwrap();
        let p = preview(s.conn(), "c1", "m1");
        assert_eq!((p.state, p.target_id.as_deref(), p.snippet.as_str()), ("ok", Some("m1"), "hello there"));
    }

    #[test]
    fn resolves_a_desktop_channel_reply_by_server_id() {
        // Desktop replies to a channel message by its SERVER row id; we store it under client_msg_id.
        let s = store();
        repo::insert_message(s.conn(), &row("cmid-1", "c1", "text", serde_json::json!({"type":"text","text":"orig","client_msg_id":"cmid-1"}), Some("orig"))).unwrap();
        repo::set_server_id(s.conn(), "cmid-1", "srv-77").unwrap();
        let p = preview(s.conn(), "c1", "srv-77");
        assert_eq!((p.state, p.target_id.as_deref()), ("ok", Some("cmid-1")));
    }

    #[test]
    fn resolves_by_client_msg_id_inside_content() {
        // Stored under an envelope id; the reply names the client_msg_id (desktop's fallback).
        let s = store();
        repo::insert_message(s.conn(), &row("env-9", "c1", "text", serde_json::json!({"type":"text","text":"x","client_msg_id":"cm-9"}), Some("x"))).unwrap();
        let p = preview(s.conn(), "c1", "cm-9");
        assert_eq!((p.state, p.target_id.as_deref()), ("ok", Some("env-9")));
    }

    #[test]
    fn never_resolves_across_conversations() {
        let s = store();
        repo::insert_message(s.conn(), &row("m1", "c2", "text", serde_json::json!({"type":"text","text":"secret"}), Some("secret"))).unwrap();
        let p = preview(s.conn(), "c1", "m1");
        assert_eq!((p.state, p.target_id, p.snippet.as_str()), ("missing", None, ""));
    }

    #[test]
    fn deleted_and_missing_are_distinct_and_leak_no_text() {
        let s = store();
        let mut d = row("m1", "c1", "text", serde_json::json!({"type":"text","text":"gone"}), Some("gone"));
        d.deleted = true;
        repo::insert_message(s.conn(), &d).unwrap();
        let p = preview(s.conn(), "c1", "m1");
        assert_eq!((p.state, p.snippet.as_str()), ("deleted", ""));
        assert_eq!(preview(s.conn(), "c1", "nope").state, "missing");
    }

    #[test]
    fn malformed_content_json_does_not_break_the_lookup() {
        let s = store();
        let mut bad = row("bad", "c1", "text", Value::Null, None);
        bad.content_json = "not json".into();
        repo::insert_message(s.conn(), &bad).unwrap();
        repo::insert_message(s.conn(), &row("e1", "c1", "text", serde_json::json!({"client_msg_id":"cm-1","text":"ok"}), Some("ok"))).unwrap();
        assert_eq!(preview(s.conn(), "c1", "cm-1").target_id.as_deref(), Some("e1"));
    }

    #[test]
    fn snippets_label_non_text_and_flatten_text() {
        let m = row("a", "c1", "attachment", serde_json::json!({"type":"attachment","filename":"cat.png","mime":"image/png"}), None);
        assert_eq!(snippet_of(&m), "Photo");
        let m = row("a", "c1", "attachment", serde_json::json!({"type":"attachment","filename":"cat.gif","mime":"image/gif"}), None);
        assert_eq!(snippet_of(&m), "GIF");
        let m = row("a", "c1", "attachment", serde_json::json!({"type":"attachment","filename":"notes.pdf","mime":"application/pdf"}), None);
        assert_eq!(snippet_of(&m), "notes.pdf");
        assert_eq!(snippet_of(&row("a", "c1", "klipy_gif", serde_json::json!({}), None)), "GIF");
        let m = row("t", "c1", "text", serde_json::json!({}), Some("line one\n\n  line   two <@u:abc:Dawson>"));
        assert_eq!(snippet_of(&m), "line one line two @Dawson");
        let long = "x".repeat(500);
        let s = snippet_of(&row("t", "c1", "text", serde_json::json!({}), Some(&long)));
        assert_eq!(s.chars().count(), SNIPPET_MAX + 1);
    }
}
