//! Desktop `messageFont.ts` / `messageSize.ts`: the whole-message font and size fields
//! (packages/shared MESSAGE_FONTS / MESSAGE_SIZES). Sender-controlled: anything unknown is the
//! default. Previews, notifications and plain text never show a font or a size.

use serde_json::Value;

/// (id, label, hint) — the picker, in desktop's order. `None` = Default (no field on the wire).
pub const FONT_OPTIONS: [(Option<&str>, &str, &str); 7] = [
    (None, "Default", "Nunito, the app font"),
    (Some("serif"), "Serif", "Lora, for longer reads"),
    (Some("mono"), "Mono", "JetBrains Mono, even columns"),
    (Some("hand"), "Handwritten", "Caveat, like a note"),
    (Some("typewriter"), "Typewriter", "Special Elite, inky keys"),
    (Some("marker"), "Marker", "Permanent Marker, bold strokes"),
    (Some("readable"), "Readable", "Atkinson Hyperlegible, easiest to read"),
];

/// (id, label, hint, scale) — Small / Normal / Large; Large is the cap.
pub const SIZE_OPTIONS: [(Option<&str>, &str, &str, f32); 3] = [
    (Some("small"), "Small", "A little quieter", 0.875),
    (None, "Normal", "The usual size", 1.0),
    (Some("large"), "Large", "Bigger, never huge", 1.5),
];
pub const MAX_MESSAGE_SCALE: f32 = 1.5;

pub fn is_message_font(s: &str) -> bool { FONT_OPTIONS.iter().any(|o| o.0 == Some(s)) }
pub fn is_message_size(s: &str) -> bool { s == "small" || s == "large" }

/// The validated font of a message's content.
pub fn message_font_of(content: &Value) -> Option<String> {
    content.get("font").and_then(Value::as_str).filter(|f| is_message_font(f)).map(str::to_owned)
}

/// The validated size of a message's content.
pub fn message_size_of(content: &Value) -> Option<String> {
    content.get("size").and_then(Value::as_str).filter(|s| is_message_size(s)).map(str::to_owned)
}

/// The scale for a size id (1 for normal / unknown), never above MAX_MESSAGE_SCALE.
pub fn size_scale_for(size: Option<&str>) -> f32 {
    let s = SIZE_OPTIONS.iter().find(|o| o.0 == size.filter(|z| is_message_size(z))).map(|o| o.3).unwrap_or(1.0);
    s.min(MAX_MESSAGE_SCALE)
}

/// Desktop `withEditFont`: an edit carries the message's complete new presentation, so its font /
/// size replace the original's and an edit without one clears it. Only known ids are written.
pub fn with_edit_style(content: &mut Value, edit: &Value) {
    if let Some(o) = content.as_object_mut() {
        o.remove("font");
        o.remove("size");
        if let Some(f) = message_font_of(edit) { o.insert("font".into(), f.into()); }
        if let Some(s) = message_size_of(edit) { o.insert("size".into(), s.into()); }
    }
}

/// `{ font, size }` into outgoing text / edit content: nothing at all for Default / Normal.
pub fn put_style(content: &mut Value, font: Option<&str>, size: Option<&str>) {
    if let Some(f) = font.filter(|f| is_message_font(f)) { content["font"] = f.into(); }
    if let Some(s) = size.filter(|s| is_message_size(s)) { content["size"] = s.into(); }
}
