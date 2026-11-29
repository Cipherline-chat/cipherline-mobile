//! The chat info page's local facts — desktop's right panel (Dashboard.tsx): the Shared tiles
//! (Media / Files / Links, counted the way desktop counts them) and the Local storage card's
//! numbers. Read from this device's database only.
use cl_store::repo;
use serde_json::Value;

use crate::engine::Engine;

/// One entry in the Shared browser.
#[derive(Clone, Debug)]
pub struct SharedItem {
    pub message_id: String,
    pub author_user_id: Option<String>,
    pub order_at: String,
    /// The link (links tab), or the attachment's file name.
    pub label: String,
    /// Attachments: the declared size in bytes (0 when unknown) and mime type; empty for a link.
    pub byte_size: i64,
    pub mime: String,
    /// Attachments only: the stored copy is marked failed / gone, so a decrypt is known to fail.
    pub failed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Shared {
    /// Pictures and videos, newest first.
    pub media: Vec<SharedItem>,
    /// Every other attachment.
    pub files: Vec<SharedItem>,
    /// One entry per link in a text message.
    pub links: Vec<SharedItem>,
}

/// The Local storage card: rows and bytes on this device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatStorage {
    pub message_count: u64,
    pub message_bytes: u64,
    pub attachment_count: u64,
    pub attachment_bytes: u64,
}

impl Engine {
    pub fn shared(&self, conversation_id: &str) -> Shared {
        let rows = self.with_read(|s| repo::messages_before(s.conn(), conversation_id, None, u32::MAX)).unwrap_or_default();
        let mut out = Shared::default();
        for m in rows.into_iter().rev() {
            if m.placeholder {
                continue;
            }
            let c: Value = serde_json::from_str(&m.content_json).unwrap_or(Value::Null);
            let item = |label: String, byte_size: i64, mime: String, failed: bool| SharedItem { message_id: m.id.clone(), author_user_id: m.author_user_id.clone(), order_at: m.order_at.clone(), label, byte_size, mime, failed };
            match m.kind.as_str() {
                "attachment" => {
                    let mime = c.get("mime").and_then(Value::as_str).unwrap_or("");
                    let name = c.get("filename").and_then(Value::as_str).map(crate::media::sanitize_filename).unwrap_or_else(|| "file".into());
                    let size = c.get("byte_size").and_then(Value::as_i64).unwrap_or(0).max(0);
                    let failed = matches!(self.with_read(|s| repo::media_for_message(s.conn(), &m.id)).ok().flatten().map(|md| md.state), Some(ref st) if st == "failed" || st == "gone");
                    let is_media = mime.starts_with("image/") || mime.starts_with("video/");
                    let it = item(name, size, mime.to_owned(), failed);
                    if is_media { out.media.push(it) } else { out.files.push(it) }
                }
                "text" => {
                    // Desktop sharedLinksOf: bare, masked and `<url>` links; never one inside code or a spoiler.
                    for url in crate::format::plain::shared_links_of(m.body_text.as_deref().unwrap_or("")) {
                        out.links.push(item(url, 0, String::new(), false));
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn chat_storage(&self, conversation_id: &str) -> ChatStorage {
        self.with_read(|s| {
            let c = s.conn();
            let (mc, mb): (i64, i64) = c.query_row(
                "SELECT COUNT(*), COALESCE(SUM(LENGTH(content_json)), 0) FROM messages WHERE conversation_id = ?1 AND deleted = 0 AND kind <> 'attachment'",
                [conversation_id], |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let media = repo::media_rows(c, Some(conversation_id), true)?;
            let (ac, ab) = (media.len() as i64, media.iter().map(|r| self.stored_media_bytes(r)).sum::<u64>() as i64);
            Ok::<_, cl_store::StoreError>(ChatStorage { message_count: mc as u64, message_bytes: mb as u64, attachment_count: ac as u64, attachment_bytes: ab as u64 })
        }).unwrap_or_default()
    }
}

impl Engine {
    /// Search this chat's history on this device (desktop "Search in chat", which filters the
    /// loaded messages; here every message the device holds). Case-insensitive, on the text as
    /// shown (mention tokens read as "@Name"). Newest first, at most `limit`.
    pub fn search_messages(&self, conversation_id: &str, query: &str, limit: usize) -> Vec<repo::Message> {
        let q = query.trim().to_lowercase();
        if q.is_empty() { return vec![]; }
        // Streamed newest-first with an early stop (repo::search_newest_first), not "load the whole conversation, then filter".
        self.with_read(|s| repo::search_newest_first(s.conn(), conversation_id, limit, &|t| crate::format::plain::matches_query(t, &q))).unwrap_or_default()
    }

    /// How many messages, counting from the newest, it takes to include `message_id` (so a jump
    /// can load enough history to show it). None when it is not in this chat.
    pub fn message_depth(&self, conversation_id: &str, message_id: &str) -> Option<u32> {
        self.with_read(|s| {
            s.conn().query_row(
                "SELECT COUNT(*) FROM messages WHERE conversation_id = ?1 AND deleted = 0
                   AND order_at >= (SELECT order_at FROM messages WHERE id = ?2 AND conversation_id = ?1)",
                [conversation_id, message_id], |r| r.get::<_, i64>(0),
            )
        }).ok().filter(|n| *n > 0).map(|n| n as u32)
    }
}

