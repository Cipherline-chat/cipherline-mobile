//! FFI for message formatting (lane composer-format, docs/handoff/composer-format.md): the
//! desktop formatter's output as data both apps draw, the composer's formatting edits, and what
//! the composer sends. Its own file so it merges cleanly with the other lanes.
use cl_sync::format::{compose, highlight::HlSeg, markdown::{SizeTag, SrcStyle}, plain, render, style, wire};

use super::{ClEngine, ClError};

/// One styled run of a formatted block. `spoilers`: every spoiler around it (hidden until each is
/// revealed). `link`: the masked link it belongs to (0: none) — label text is never linkified.
#[derive(uniffi::Record)]
pub struct FmtRunFfi {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub spoilers: Vec<u32>,
    /// "small" / "large" (absolute: 15 x 0.875 / 1.5), or None.
    pub size: Option<String>,
    pub link: u32,
}

#[derive(uniffi::Record)]
pub struct HlSegFfi {
    pub text: String,
    /// kw / str / num / com / lit / fn / type / prop / tag / attr / add / del / meta, or None.
    pub kind: Option<String>,
}

#[derive(uniffi::Enum)]
pub enum FmtKindFfi {
    /// `pad`: a blank line follows (another block comes after it).
    Para { pad: bool },
    Heading { level: u8 },
    Subtext,
    Item { ordered: bool, number: u64, depth: u32 },
    Code { lang: Option<String>, code: String, segs: Vec<HlSegFfi>, clipped: bool },
}

#[derive(uniffi::Record)]
pub struct FmtBlockFfi {
    pub kind: FmtKindFfi,
    pub runs: Vec<FmtRunFfi>,
    /// The quote this block is inside (consecutive blocks with the same non-zero id = one quote).
    pub quote: u32,
}

/// A masked link `[label](https://…)`: always confirmed before opening, naming the destination;
/// `deceptive` (the label names another site) / `punycode` turn the confirm into a warning.
#[derive(uniffi::Record)]
pub struct FmtLinkFfi {
    pub id: u32,
    pub url: String,
    pub label: String,
    pub target_host: String,
    pub label_host: Option<String>,
    pub deceptive: bool,
    pub punycode: bool,
}

#[derive(uniffi::Record)]
pub struct FormattedFfi {
    /// Nothing to format: draw `plain_text` exactly as before (escapes resolved).
    pub plain: bool,
    pub plain_text: String,
    pub blocks: Vec<FmtBlockFfi>,
    pub links: Vec<FmtLinkFfi>,
    pub spoiler_count: u32,
}

fn seg(s: HlSeg) -> HlSegFfi { HlSegFfi { text: s.text, kind: s.kind.map(|k| k.id().to_owned()) } }

/// Desktop `renderFormatted` as data. `truncated`: a long message's cut-down preview.
#[uniffi::export]
pub fn format_message(text: String, truncated: bool) -> FormattedFfi {
    let r = render::render(&text, truncated);
    FormattedFfi {
        plain: r.plain,
        plain_text: r.plain_text,
        spoiler_count: r.spoiler_count,
        links: r.links.into_iter().map(|l| FmtLinkFfi { id: l.id, url: l.url, label: l.label, target_host: l.check.target_host, label_host: l.check.label_host, deceptive: l.check.deceptive, punycode: l.check.punycode }).collect(),
        blocks: r.blocks.into_iter().map(|b| FmtBlockFfi {
            quote: b.quote,
            runs: b.runs.into_iter().map(|x| FmtRunFfi {
                text: x.text, bold: x.bold, italic: x.italic, underline: x.underline, strike: x.strike, code: x.code,
                spoilers: x.spoilers, size: x.size.map(|s| s.id().to_owned()), link: x.link,
            }).collect(),
            kind: match b.kind {
                render::RKind::Para { pad } => FmtKindFfi::Para { pad },
                render::RKind::Heading { level } => FmtKindFfi::Heading { level },
                render::RKind::Subtext => FmtKindFfi::Subtext,
                render::RKind::Item { ordered, number, depth } => FmtKindFfi::Item { ordered, number, depth },
                render::RKind::Code { lang, code, segs, clipped } => FmtKindFfi::Code { lang, code, segs: segs.into_iter().map(seg).collect(), clipped },
            },
        }).collect(),
    }
}

/// Desktop `toPlainText`: formatting removed, spoilers as "[spoiler]", tokens as `@name` — for
/// the "Replying to" bar, sheets' previews, copies of a preview.
#[uniffi::export]
pub fn format_plain(text: String) -> String { plain::to_plain_text(&text) }

/// A composer edit: the new text and selection (UTF-16 offsets, as Kotlin / NSString index).
#[derive(uniffi::Record)]
pub struct ComposeEditFfi { pub value: String, pub sel_start: u32, pub sel_end: u32 }

fn ed(e: compose::Edit) -> ComposeEditFfi { ComposeEditFfi { value: e.value, sel_start: e.sel_start as u32, sel_end: e.sel_end as u32 } }

/// A toolbar action (bold, italic, underline, strike, code, spoiler, quote, bullet, number,
/// heading, codeBlock, link) on the selection — desktop `applyFormat`. Unknown: unchanged.
#[uniffi::export]
pub fn format_compose(value: String, sel_start: u32, sel_end: u32, action: String) -> ComposeEditFfi {
    match compose::Action::from_id(&action) {
        Some(a) => ed(compose::apply_format(&value, sel_start as usize, sel_end as usize, a)),
        None => ComposeEditFfi { value, sel_start, sel_end },
    }
}

/// Text size for the selection or what is typed next ("small" / "large" / None = normal).
#[uniffi::export]
pub fn format_set_size(value: String, sel_start: u32, sel_end: u32, size: Option<String>) -> ComposeEditFfi {
    ed(compose::set_size(&value, sel_start as usize, sel_end as usize, size.as_deref()))
}

/// The newline key on a list line: the next item (or end the list on an empty one); None = a plain newline.
#[uniffi::export]
pub fn format_continue_list(value: String, sel_start: u32, sel_end: u32) -> Option<ComposeEditFfi> {
    compose::continue_list(&value, sel_start as usize, sel_end as usize).map(ed)
}

#[derive(uniffi::Record)]
pub struct FormatActiveFfi {
    /// Action ids that are on across the selection / at the caret (pressed buttons).
    pub actions: Vec<String>,
    pub heading_level: u8,
    /// "small" / "large" / "normal" / "mixed".
    pub size: String,
}

#[uniffi::export]
pub fn format_active(value: String, sel_start: u32, sel_end: u32) -> FormatActiveFfi {
    let a = compose::active_at(&value, sel_start as usize, sel_end as usize);
    FormatActiveFfi { actions: a.actions, heading_level: a.heading_level, size: a.size }
}

/// One styled stretch of the composer's own text. `style`: bold, italic, underline, strike,
/// spoiler, code, codeBlock, link, small, large, h1, h2, h3, subtext, quote, marker (syntax, drawn faint).
#[derive(uniffi::Record)]
pub struct FieldSpanFfi { pub start: u32, pub end: u32, pub style: String }

fn style_id(s: SrcStyle) -> &'static str {
    match s {
        SrcStyle::Bold => "bold", SrcStyle::Italic => "italic", SrcStyle::Underline => "underline", SrcStyle::Strike => "strike",
        SrcStyle::Spoiler => "spoiler", SrcStyle::Code => "code", SrcStyle::CodeBlock => "codeBlock", SrcStyle::Link => "link",
        SrcStyle::Small => "small", SrcStyle::Large => "large", SrcStyle::Heading1 => "h1", SrcStyle::Heading2 => "h2", SrcStyle::Heading3 => "h3",
        SrcStyle::Subtext => "subtext", SrcStyle::Quote => "quote", SrcStyle::Marker => "marker",
    }
}

#[uniffi::export]
pub fn format_field_spans(value: String) -> Vec<FieldSpanFfi> {
    compose::field_spans(&value).into_iter().map(|s| FieldSpanFfi { start: s.start as u32, end: s.end as u32, style: style_id(s.style).to_owned() }).collect()
}

/// What the composer sends for its markup: desktop's composer bytes for the same formatting, and
/// the per-message size when every character has the same one.
#[derive(uniffi::Record)]
pub struct OutgoingFfi { pub text: String, pub size: Option<String> }

#[uniffi::export]
pub fn format_outgoing(markup: String) -> OutgoingFfi {
    let (text, size) = wire::outgoing(&markup);
    OutgoingFfi { text, size: size.map(|s: SizeTag| s.id().to_owned()) }
}

/// For an edit: the message's `size` field as spans over all of its text (desktop applyMessageSize).
#[uniffi::export]
pub fn format_apply_message_size(text: String, size: Option<String>) -> String {
    match size.as_deref() {
        Some(z @ ("small" | "large")) if !text.is_empty() => compose::set_size(&text, 0, text.encode_utf16().count(), Some(z)).value,
        _ => text,
    }
}

/// A message's whole-message font / size (validated; unknown = default).
#[derive(uniffi::Record)]
pub struct MessageStyleFfi { pub font: Option<String>, pub size: Option<String>, pub scale: f32 }

#[uniffi::export]
pub fn message_style(content_json: String) -> MessageStyleFfi {
    let v: serde_json::Value = serde_json::from_str(&content_json).unwrap_or(serde_json::Value::Null);
    let size = style::message_size_of(&v);
    MessageStyleFfi { font: style::message_font_of(&v), scale: style::size_scale_for(size.as_deref()), size }
}

/// A picker row (font or size). `id` None = Default / Normal.
#[derive(uniffi::Record)]
pub struct StyleOptionFfi { pub id: Option<String>, pub label: String, pub hint: String, pub scale: f32 }

#[uniffi::export]
pub fn message_font_options() -> Vec<StyleOptionFfi> {
    style::FONT_OPTIONS.iter().map(|o| StyleOptionFfi { id: o.0.map(str::to_owned), label: o.1.into(), hint: o.2.into(), scale: 1.0 }).collect()
}

#[uniffi::export]
pub fn message_size_options() -> Vec<StyleOptionFfi> {
    style::SIZE_OPTIONS.iter().map(|o| StyleOptionFfi { id: o.0.map(str::to_owned), label: o.1.into(), hint: o.2.into(), scale: o.3 }).collect()
}

#[uniffi::export]
impl ClEngine {
    /// `send_text` with the composer's font / size (None = Default / Normal: no field).
    pub fn send_text_styled(&self, conversation_id: String, text: String, reply_to_id: Option<String>, font: Option<String>, size: Option<String>) -> Result<String, ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.send_reply_styled(&conversation_id, &text, reply_to_id.as_deref(), font.as_deref(), size.as_deref())?)
    }

    /// `edit_message` carrying the message's complete new font / size (none = cleared, as desktop).
    pub fn edit_message_styled(&self, id: String, text: String, font: Option<String>, size: Option<String>) -> Result<(), ClError> {
        let _g = self.rt.enter();
        Ok(self.engine.edit_message_styled(&id, &text, font.as_deref(), size.as_deref())?)
    }
}
