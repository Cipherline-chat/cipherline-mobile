//! What a notification line says for one message — the banner twin of the in-app chat-list
//! preview, but more specific for attachments ("Photo", "GIF", "Video", the file's name) so a
//! server-channel banner is never just "Sent an attachment".
//!
//! Pure over the stored row (kind, `body_text`, `content_json`): nothing here touches the
//! network or the store, so it is unit-tested.
use serde_json::Value;

use crate::preview::{classify, FileKind};
use crate::text::{conversation_preview, mentions_to_display, preview_plain};

/// Longest line a banner carries (Android truncates its own way; this bounds the work).
const MAX_CHARS: usize = 240;

#[derive(Clone, Debug, PartialEq)]
pub struct NotifPreview {
    /// The line itself: text with @mentions shown as `@Name`, or "Photo" / "GIF" / "Video" / file name.
    pub text: String,
    /// `image` | `gif` | `video` | `audio` | `file` when the message is an attachment; the banner
    /// may add the picture itself for `image` / `gif`.
    pub media: Option<&'static str>,
}

fn clip(s: String) -> String {
    // Attacker-chosen text: no bidi / zero-width / control characters on a lock screen (ZWJ stays for emoji).
    let s = crate::invisible::strip_labels(&s);
    if s.chars().count() <= MAX_CHARS {
        return s;
    }
    let mut t: String = s.chars().take(MAX_CHARS - 1).collect();
    t.push('…');
    t
}

/// The preview of a stored message row.
pub fn notif_preview(kind: &str, body_text: Option<&str>, content_json: &str) -> NotifPreview {
    match kind {
        "text" if crate::stickers::ref_of_json(content_json).is_some() => {
            NotifPreview { text: clip(crate::stickers::preview_text(content_json).unwrap_or_default()), media: None }
        }
        "text" => {
            let t = mentions_to_display(&preview_plain(body_text.unwrap_or("")));
            NotifPreview { text: if t.trim().is_empty() { "New message".into() } else { clip(t) }, media: None }
        }
        "attachment" => {
            let c: Value = serde_json::from_str(content_json).unwrap_or(Value::Null);
            let name = c.get("filename").and_then(Value::as_str).unwrap_or("");
            let mime = c.get("mime").and_then(Value::as_str).unwrap_or("");
            let (label, media): (String, &'static str) = match classify(mime, name) {
                FileKind::Image => ("Photo".into(), "image"),
                FileKind::Gif => ("GIF".into(), "gif"),
                FileKind::Video => ("Video".into(), "video"),
                FileKind::Audio => ("Audio".into(), "audio"),
                _ => (if name.is_empty() { "File".into() } else { crate::media::sanitize_filename(name) }, "file"),
            };
            NotifPreview { text: clip(label), media: Some(media) }
        }
        "klipy_gif" => NotifPreview { text: "GIF".into(), media: Some("gif") },
        "server_invite" => NotifPreview { text: "Server invite".into(), media: None },
        // Desktop: says only that a gift arrived, never what it is.
        "pro_gift" => NotifPreview { text: "🎁 Sent you a gift".into(), media: None },
        _ => NotifPreview { text: conversation_preview(kind, body_text, false), media: None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn att(name: &str, mime: &str) -> String {
        serde_json::json!({ "type": "attachment", "filename": name, "mime": mime }).to_string()
    }

    #[test]
    fn text_shows_mentions_as_names_and_drops_markdown() {
        let p = notif_preview("text", Some("hey <@u:1:Sam> **look** at <:party:77>"), "{}");
        assert_eq!(p.text, "hey @Sam look at :party:");
        assert_eq!(p.media, None);
    }

    #[test]
    fn empty_text_is_a_generic_line_not_blank() {
        assert_eq!(notif_preview("text", None, "{}").text, "New message");
        assert_eq!(notif_preview("text", Some("   "), "{}").text, "New message");
    }

    #[test]
    fn attachments_say_what_they_are() {
        assert_eq!(notif_preview("attachment", None, &att("IMG_1.png", "image/png")), NotifPreview { text: "Photo".into(), media: Some("image") });
        assert_eq!(notif_preview("attachment", None, &att("x.gif", "image/gif")).text, "GIF");
        assert_eq!(notif_preview("attachment", None, &att("clip.mp4", "video/mp4")).text, "Video");
        assert_eq!(notif_preview("attachment", None, &att("memo.m4a", "audio/mp4")).text, "Audio");
        let f = notif_preview("attachment", None, &att("Q3 report.pdf", "application/pdf"));
        assert_eq!((f.text.as_str(), f.media), ("Q3 report.pdf", Some("file")));
        assert_eq!(notif_preview("attachment", None, "{}").text, "File");
    }

    #[test]
    fn gifs_and_invites_and_the_rest() {
        assert_eq!(notif_preview("klipy_gif", None, "{}").text, "GIF");
        assert_eq!(notif_preview("server_invite", None, "{}").text, "Server invite");
        assert_eq!(notif_preview("safety_number", None, "{}").text, "Shared a safety code");
    }

    #[test]
    fn long_text_is_clipped() {
        let p = notif_preview("text", Some(&"a".repeat(1000)), "{}");
        assert_eq!(p.text.chars().count(), MAX_CHARS);
        assert!(p.text.ends_with('…'));
    }

    /// Audit I-08: a peer's file name reaches the lock screen sanitised: `invoice<RLO>fdp.exe` must not read as a PDF.
    #[test]
    fn an_attachment_file_name_in_a_banner_is_sanitised_and_bounded() {
        let p = notif_preview("attachment", None, &att("invoice\u{202e}fdp.exe", "application/octet-stream"));
        assert_eq!(p.text, "invoicefdp.exe");
        let long = notif_preview("attachment", None, &att(&"n".repeat(5000), "application/octet-stream"));
        assert!(long.text.chars().count() <= MAX_CHARS);
        let t = notif_preview("text", Some("pay\u{202e} now\u{200b}\u{3164}!"), "{}");
        assert_eq!(t.text, "pay now!");
    }
}
