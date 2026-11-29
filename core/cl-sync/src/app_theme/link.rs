//! Theme LINKS — desktop `theme/themeLink.ts`. A custom theme shared as a URL:
//!
//!   https://cipherline.chat/theme#clth1.<base64url JSON>
//!   cipherline://theme#clth1.<base64url JSON>          (opens the app)
//!
//! The theme lives in the FRAGMENT, which no browser sends to a server. In Cipherline the link rides in an
//! ordinary E2EE text message and the chat renders a card from it on the device: no fetch of any kind, ever.
//! A link is decoded with exactly the share-code validator (colours kept exactly as given; no readability guard).
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use super::{decode_share_code, encode_share_code, CustomThemeDef, Normalized};

pub const LINK_BASE: &str = "https://cipherline.chat/theme#";
pub const DEEP_LINK_BASE: &str = "cipherline://theme#";
/// The longest share code a link may carry.
pub const LINK_CODE_MAX: usize = 1024;

pub fn build_link(def: &CustomThemeDef) -> String { format!("{LINK_BASE}{}", encode_share_code(def)) }

/// `clth1.` + base64url, ≤ 1024 chars: SHAPE only.
pub fn is_code_shape(code: &str) -> bool {
    code.len() <= LINK_CODE_MAX
        && code.strip_prefix("clth1.").is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

pub fn build_deep_link(code: &str) -> Option<String> { is_code_shape(code).then(|| format!("{DEEP_LINK_BASE}{code}")) }

/// JavaScript `decodeURIComponent` (strict: a bad escape or invalid UTF-8 fails).
fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A URL fragment (`#clth1.…`, with or without the `#`) -> the share code, or None.
pub fn code_from_fragment(hash: &str) -> Option<String> {
    let mut s = hash.strip_prefix('#').unwrap_or(hash).to_owned();
    if s.contains('%') { s = decode_uri_component(&s)?; }
    let t = s.trim_matches(super::js_space);
    is_code_shape(t).then(|| t.to_owned())
}

/// `^https?://cipherline\.chat/theme/?#` case-insensitively -> the rest after `#`.
fn after_theme_prefix(url: &str) -> Option<&str> {
    let lower = url.get(..url.len().min(40))?.to_ascii_lowercase();
    for p in ["https://cipherline.chat/theme#", "https://cipherline.chat/theme/#", "http://cipherline.chat/theme#", "http://cipherline.chat/theme/#"] {
        if lower.starts_with(p) { return url.get(p.len()..); }
    }
    None
}

/// Is `url` a theme link at all (readable or not)?
pub fn is_theme_link_url(url: &str) -> bool { after_theme_prefix(url).is_some() }

/// A theme link -> its share code (shape-checked).
pub fn code_from_link(url: &str) -> Option<String> {
    if url.encode_utf16().count() > LINK_CODE_MAX + 64 { return None; }
    let rest = after_theme_prefix(url)?;
    // Desktop's `(.*)` stops at a line break.
    let rest = rest.split(['\n', '\r', '\u{2028}', '\u{2029}']).next().unwrap_or("");
    if rest.len() != after_theme_prefix(url)?.len() { return None; }
    code_from_fragment(rest)
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkParse { None, Invalid, Ok { code: String, theme: Normalized } }

/// What a URL in a message is, for the chat card.
pub fn parse_link(url: &str) -> LinkParse {
    if !is_theme_link_url(url) { return LinkParse::None; }
    let Some(code) = code_from_link(url) else { return LinkParse::Invalid };
    match decode_share_code(&code) { Ok(theme) => LinkParse::Ok { code, theme }, Err(_) => LinkParse::Invalid }
}

/// `cipherline://theme#clth1.…` -> the share code.
pub fn code_from_deep_link(url: &str) -> Option<String> {
    if url.encode_utf16().count() > DEEP_LINK_BASE.len() + LINK_CODE_MAX { return None; }
    let lower = url.get(..url.len().min(24)).map(str::to_ascii_lowercase)?;
    let rest = ["cipherline://theme#", "cipherline://theme/#"].iter().find(|p| lower.starts_with(**p)).map(|p| &url[p.len()..])?;
    if rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) { return None; }
    code_from_fragment(rest)
}

/// The "Send to a friend" message: the optional note, then the link on its own line.
pub fn share_message(def: &CustomThemeDef, note: &str) -> String {
    let link = build_link(def);
    let n = note.trim();
    let n = super::js_slice(n, 300);
    let n = n.trim();
    if n.is_empty() { link } else { format!("{n}\n{link}") }
}

fn label_memo() -> &'static Mutex<VecDeque<(String, String)>> {
    static M: OnceLock<Mutex<VecDeque<(String, String)>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// "Theme: Ocean" for a valid link, "Theme link" for one that can't be read. Memoised (100).
pub fn link_label(url: &str) -> String {
    if let Some((_, l)) = label_memo().lock().unwrap().iter().find(|(u, _)| u == url) { return l.clone(); }
    let label = match parse_link(url) { LinkParse::Ok { theme, .. } => format!("Theme: {}", theme.def.name), _ => "Theme link".to_owned() };
    let mut m = label_memo().lock().unwrap();
    m.push_back((url.to_owned(), label.clone()));
    if m.len() > 100 { m.pop_front(); }
    label
}

/// Plain-text previews: every bare theme link reads as "Theme: Ocean".
pub fn label_links(text: &str) -> String {
    if !text.to_ascii_lowercase().contains("cipherline.chat/theme") { return text.to_owned(); }
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let lower = text.to_ascii_lowercase();
    while i < text.len() {
        let rest = &lower[i..];
        let hit = ["https://cipherline.chat/theme", "http://cipherline.chat/theme"].iter().find(|p| rest.starts_with(**p));
        if let Some(p) = hit {
            let mut j = i + p.len();
            if lower[j..].starts_with('/') { j += 1; }
            if lower[j..].starts_with("#clth1.") {
                let mut k = j + 7;
                let bytes = text.as_bytes();
                while k < text.len() && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'_' || bytes[k] == b'-') { k += 1; }
                if k > j + 7 {
                    out.push_str(&link_label(&text[i..k]));
                    i = k;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
