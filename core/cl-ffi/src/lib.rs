//! The API surface the native apps call. Everything crosses the boundary through UniFFI, so the
//! Swift and Kotlin bindings are generated, never hand-written.
//!
//! Phase 2 exposes only the crypto self-test: proof that the bindings, the build for each target
//! and the on-device crypto all work, with real timings.
mod audio_link;
mod engine;
mod rn_import;
mod selftest;

uniffi::setup_scaffolding!();

pub use engine::*;
pub use rn_import::*;
pub use selftest::{run_crypto_self_test, SelfTestCase, SelfTestReport};

/// The core's version, for the app's About / diagnostics screen.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// A run of message text: plain text, or a pill (desktop ChatPane's renderer).
#[derive(uniffi::Enum)]
pub enum TextSegmentFfi {
    Text { text: String },
    /// `me`: it names the viewer (or is @everyone / @here) — the row gets the mention wash.
    UserMention { user_id: Option<String>, label: String, me: bool },
    RoleMention { role_id: String, label: String },
    Emoji { name: String, id: String },
}

/// Split a message into text and mention / emoji pills. `me` = the viewer's user id.
#[uniffi::export]
pub fn text_segments(text: String, me: Option<String>) -> Vec<TextSegmentFfi> {
    cl_sync::text::segments(&text, me.as_deref())
        .into_iter()
        .map(|s| match s {
            cl_sync::text::Segment::Text(t) => TextSegmentFfi::Text { text: t },
            cl_sync::text::Segment::UserMention { id, label, me } => TextSegmentFfi::UserMention { user_id: id, label, me },
            cl_sync::text::Segment::RoleMention { id, label } => TextSegmentFfi::RoleMention { role_id: id, label },
            cl_sync::text::Segment::Emoji { name, id } => TextSegmentFfi::Emoji { name, id },
        })
        .collect()
}

/// Desktop's `mentionsMe`: the message pings the viewer (row highlight).
#[uniffi::export]
pub fn mentions_me(text: String, me: String) -> bool {
    cl_sync::text::mentions_me(&text, &me)
}

/// One person picked from the composer's @ list.
#[derive(uniffi::Record)]
pub struct MentionPickFfi {
    pub user_id: String,
    pub name: String,
}

/// The composer's `@Name` → the wire token `<@u:id:Name>` for each picked person.
#[uniffi::export]
pub fn encode_mentions(text: String, picked: Vec<MentionPickFfi>) -> String {
    let picks: Vec<(String, String)> = picked.into_iter().map(|p| (p.user_id, p.name)).collect();
    cl_sync::text::encode_mentions(&text, &picks)
}

/// Desktop's retention countdown for `remaining_ms`: the row badge (`5h`, `3d`, `2w`, `4mo`,
/// `!`) and the status line ("Deletes in 5 hours", "Deletion pending").
#[derive(uniffi::Record)]
pub struct ExpiryLabelsFfi {
    pub compact: String,
    pub verbose: String,
}

#[uniffi::export]
pub fn expiry_labels(remaining_ms: i64) -> ExpiryLabelsFfi {
    let (compact, verbose) = cl_sync::retention::expiry_labels(remaining_ms);
    ExpiryLabelsFfi { compact, verbose }
}

/// A retention choice's label ("Forever", "1 year", … "24 hours").
#[uniffi::export]
pub fn retention_label(choice: String) -> String {
    cl_sync::retention::choice_label(&choice).into()
}

/// The choices, least to most restrictive: messages, or attachments (which add 24 hours).
#[uniffi::export]
pub fn retention_choices(attachment: bool) -> Vec<String> {
    let c: &[&str] = if attachment { &cl_sync::retention::ATTACHMENT_CHOICES } else { &cl_sync::retention::MESSAGE_CHOICES };
    c.iter().map(|s| s.to_string()).collect()
}

/// A web link inside a message: its UTF-16 range (what Kotlin and Swift strings index) and the URL.
#[derive(uniffi::Record)]
pub struct LinkRangeFfi {
    pub start: u32,
    pub end: u32,
    pub url: String,
}

/// The `https?://` links in `text` (desktop opens nothing else).
#[uniffi::export]
pub fn find_links(text: String) -> Vec<LinkRangeFfi> {
    let u16_at = |b: usize| text[..b].encode_utf16().count() as u32;
    cl_sync::text::find_urls(&text).into_iter().map(|(s, e, url)| LinkRangeFfi { start: u16_at(s), end: u16_at(e), url }).collect()
}

/// The native emoji in `text` as UTF-16 ranges (desktop draws each at 1.25em inside text; T9).
#[uniffi::export]
pub fn emoji_spans(text: String) -> Vec<LinkRangeFfi> {
    let u16_at = |b: usize| text[..b].encode_utf16().count() as u32;
    cl_sync::text::emoji_spans(&text)
        .into_iter()
        .map(|(s, e)| LinkRangeFfi { start: u16_at(s), end: u16_at(e), url: String::new() })
        .collect()
}

/// A long message's collapsed form (desktop LongMessage): the preview, how many UTF-16 units
/// it leaves out, and the footer label. None when the text is not long (≤ 3 000 units).
#[derive(uniffi::Record)]
pub struct LongMessageFfi {
    pub preview: String,
    pub hidden: u32,
    /// "Long message · 12,345 characters · ~3 min read"
    pub label: String,
    /// "12,345 characters · ~3 min read" (the full-screen reader's subtitle).
    pub stats: String,
}

#[uniffi::export]
pub fn long_message(text: String) -> Option<LongMessageFfi> {
    if !cl_sync::long_message::is_long(&text) {
        return None;
    }
    let (preview, hidden) = cl_sync::long_message::collapsed_preview(&text);
    let label = cl_sync::long_message::label(&text);
    let stats = label.trim_start_matches("Long message · ").to_owned();
    Some(LongMessageFfi { preview, hidden: hidden as u32, label, stats })
}

/// The composer's near-limit counter for a draft of `length` UTF-16 units, or None.
#[derive(uniffi::Record)]
pub struct CharCounterFfi {
    /// "10,000 left" or "Limit reached".
    pub text: String,
    pub full: bool,
    /// In the last 2 % (desktop `is-near`).
    pub near: bool,
}

#[uniffi::export]
pub fn char_counter(length: u32) -> Option<CharCounterFfi> {
    cl_sync::long_message::char_counter(length as usize).map(|(text, full, near)| CharCounterFfi { text, full, near })
}

/// The composer's cap in UTF-16 units (desktop MAX_TEXT_MESSAGE_LENGTH).
#[uniffi::export]
pub fn max_text_length() -> u32 {
    cl_sync::long_message::MAX_TEXT_LENGTH as u32
}

/// Can a reported message go as VERIFIED (message franking), and the text that will go / why not.
#[derive(uniffi::Record)]
pub struct ReportProofFfi { pub verified: bool, pub preview: String, pub why: String }

/// The API's verdict on a filed report: `verified` / `unverified` / `none`.
#[derive(uniffi::Record)]
pub struct ReportVerdictFfi { pub evidence: String, pub reason: Option<String>, pub report_id: Option<String> }

/// One emoji / sticker of a reported message: `source` = `server` | `personal`; `state` = `server` (the API copies it) | `included`
/// (this device's image is sent with the report) | `not_on_device` | `too_large` | `over_limit` (only its name is sent).
#[derive(uniffi::Record)]
pub struct ReportEmojiItemFfi { pub name: String, pub id: String, pub source: String, pub state: String }

/// How many personal images went up after a report was filed, and how many could not.
#[derive(uniffi::Record)]
pub struct ReportEmojiResultFfi { pub attached: u32, pub failed: u32 }

/// A report reason: the value sent and desktop's label.
#[derive(uniffi::Record)]
pub struct ReportTypeFfi {
    pub value: String,
    pub label: String,
}

#[uniffi::export]
pub fn report_types() -> Vec<ReportTypeFfi> {
    cl_sync::profile::REPORT_TYPES.iter().map(|(v, l)| ReportTypeFfi { value: v.to_string(), label: l.to_string() }).collect()
}

/// KLIPY's required copy (contract §8): the opt-in notice and the no-key message.
#[uniffi::export]
pub fn klipy_notice_text() -> String { cl_sync::klipy::COPY_NOTICE.into() }

#[uniffi::export]
pub fn klipy_unavailable_text() -> String { cl_sync::klipy::COPY_UNAVAILABLE.into() }
