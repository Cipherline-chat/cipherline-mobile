//! Link embeds built by the SENDER — the cross-client contract, ported verbatim from desktop
//! `packages/shared/link-embeds.ts` (2026-11-23, monorepo `staging-int-2026-11-23-s` @ ece717be4;
//! docs/plans/embeds-mobile-parity.md, docs/plans/embeds.md §4).
//!
//! The sender's device visits the link and puts a small preview INSIDE the end-to-end encrypted message:
//! `{ type: 'text', text, embeds: [LinkEmbed, …] }`. A reader draws it with no request to the linked site.
//! The sender is untrusted, so every reader runs [`sanitize_link_embeds`] against the links IT finds in the
//! text ([`crate::format::plain::embed_urls_of`], desktop `embedUrlsOf`) before drawing anything:
//!   - at most [`MAX_PER_MESSAGE`], in order, one per URL, each tied to a visible link;
//!   - text fields are plain text (never markup), stripped of control / bidi-override characters, capped;
//!   - `color` is `#rrggbb`; `media.url` https without credentials or port; `player.provider` allowlisted with
//!     a well-formed id (the player URL is built by the READER, never taken from the message);
//!   - thumbnails are one of [`THUMB_MIMES`], within the size caps, an attachment reference or inline bytes
//!     (and a reader checks magic bytes after decoding: [`image_magic_matches`]);
//!   - the text part of all embeds together is capped at [`MAX_JSON_BYTES`] (inline picture bytes excluded),
//!     measured on the same JSON desktop measures (key order and number format match `JSON.stringify`).
//!
//! Values stay `serde_json::Value` objects (as on desktop) so a stored row round-trips byte for byte; typed
//! views for drawing are in [`crate::link_providers`] / the FFI.
//!
//! Shared with lane `embeds-send` (the phone's sender side): see the sender-side link-preview code in this crate.
use serde_json::{Map, Value};

pub const MAX_PER_MESSAGE: usize = 5;
/** The JSON of all embeds of one message, inline thumbnail bytes excluded. */
pub const MAX_JSON_BYTES: usize = 8 * 1024;
/// A thumbnail after the sender's re-encode.
pub const THUMB_MAX_BYTES: i64 = 150 * 1024;
/// Thumbnails up to this size ride inline (`inline_b64`) instead of as an attachment.
pub const THUMB_INLINE_MAX_BYTES: i64 = 12 * 1024;
pub const THUMB_MAX_SIDE: i64 = 4096;
/// Pictures a post card may carry (a tweet's photos, a Reddit gallery), besides `thumb`.
pub const MAX_IMAGES: usize = 4;

pub const KINDS: [&str; 5] = ["card", "image", "video", "player", "post"];
pub const PLAYER_PROVIDERS: [&str; 3] = ["youtube", "twitch", "tiktok"];
pub const MEDIA_MIMES: [&str; 7] = ["video/mp4", "video/webm", "video/quicktime", "image/gif", "image/png", "image/jpeg", "image/webp"];
pub const THUMB_MIMES: [&str; 3] = ["image/webp", "image/jpeg", "image/png"];

/// Field caps (characters, after cleaning).
pub mod field_max {
    pub const SITE: usize = 80;
    pub const TITLE: usize = 256;
    pub const DESCRIPTION: usize = 350;
    pub const AUTHOR: usize = 120;
    pub const TAG: usize = 40;
    pub const HANDLE: usize = 64;
    pub const POST_TEXT: usize = 700;
}

// ── helpers ────────────────────────────────────────────────────────────────

/// JS `\s` (the characters `String.prototype.trim` and `/\s+/` treat as space).
fn js_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// Desktop `cleanEmbedText`: plain display text — no control or bidi-override characters, whitespace
/// collapsed, at most `max` characters (code points; an over-long one ends in `…`).
pub fn clean_embed_text(v: Option<&Value>, max: usize) -> Option<String> {
    let s = v?.as_str()?;
    let mut out = String::new();
    let mut n = 0usize;
    for ch in s.chars() {
        n += 1;
        if n > max * 4 + 64 { break; } // never walk an absurd string
        let c = ch as u32;
        if c < 0x20 || c == 0x7f || (0x80..0xa0).contains(&c) { out.push(' '); continue; }
        if (0x202a..=0x202e).contains(&c) || (0x2066..=0x2069).contains(&c) || c == 0x200e || c == 0x200f || c == 0x061c || c == 0xfeff { continue; }
        out.push(ch);
    }
    // out.replace(/\s+/g, ' ').trim()
    let mut collapsed = String::with_capacity(out.len());
    let mut in_space = false;
    for ch in out.chars() {
        if js_space(ch) {
            if !in_space { collapsed.push(' '); }
            in_space = true;
        } else {
            collapsed.push(ch);
            in_space = false;
        }
    }
    let t = collapsed.trim_matches(js_space);
    if t.is_empty() { return None; }
    let count = t.chars().count();
    if count > max {
        let head: String = t.chars().take(max - 1).collect();
        Some(format!("{}…", head.trim_end_matches(js_space)))
    } else {
        Some(t.to_owned())
    }
}

/// Desktop `normalizeEmbedColor`: `#rgb` / `#rrggbb` (any case) → lower-case `#rrggbb`.
pub fn normalize_color(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim_matches(js_space).to_lowercase();
    let hex = |b: &str| b.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
    let b = s.strip_prefix('#')?;
    if b.len() == 6 && hex(b) { return Some(s); }
    if b.len() == 3 && hex(b) {
        let c: Vec<char> = b.chars().collect();
        return Some(format!("#{0}{0}{1}{1}{2}{2}", c[0], c[1], c[2]));
    }
    None
}

/// Desktop `safeEmbedHttpsUrl`: an https URL without credentials or an explicit port, bounded; its
/// serialized form (WHATWG `href`), else None.
pub fn safe_https_url(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    if s.is_empty() || s.encode_utf16().count() > 2048 { return None; }
    let u = url::Url::parse(s).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() { return None; }
    let href = u.to_string();
    (href.len() <= 2048).then_some(href)
}

/// JS `Number.isInteger(v) && lo <= v <= hi` for a JSON number.
fn int_in(v: Option<&Value>, lo: i64, hi: i64) -> Option<i64> {
    let v = v?;
    let n = if let Some(i) = v.as_i64() { i } else {
        let f = v.as_f64()?;
        if !f.is_finite() || f.fract() != 0.0 || f < lo as f64 || f > hi as f64 { return None; }
        f as i64
    };
    (lo..=hi).contains(&n).then_some(n)
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' } else { c.is_ascii_hexdigit() })
}
fn is_b64_char(c: u8) -> bool { c.is_ascii_alphanumeric() || c == b'+' || c == b'/' }
/// AES-256 raw key, standard base64 (32 bytes → 44 chars).
fn is_key_b64(s: &str) -> bool { let b = s.as_bytes(); b.len() == 44 && b[..43].iter().all(|c| is_b64_char(*c)) && b[43] == b'=' }
/// 12-byte AES-GCM IV, standard base64 (16 chars).
fn is_nonce_b64(s: &str) -> bool { s.len() == 16 && s.bytes().all(is_b64_char) }

/// Desktop `base64DecodedLength`: decoded byte length of standard base64, or None when it is not base64.
pub fn base64_decoded_length(b64: &str) -> Option<usize> {
    let b = b64.as_bytes();
    if b.is_empty() || b.len() % 4 != 0 { return None; }
    let body = b64.trim_end_matches('=');
    let pad = b.len() - body.len();
    if pad > 2 || body.is_empty() || !body.bytes().all(is_b64_char) { return None; }
    Some((b.len() / 4) * 3 - pad)
}

/// Desktop `sanitizeEmbedImage`: exactly one source (attachment ref or inline bytes), within the caps.
pub fn sanitize_embed_image(v: Option<&Value>) -> Option<Value> {
    let o = v?.as_object()?;
    let mime = o.get("mime").and_then(Value::as_str).filter(|m| THUMB_MIMES.contains(m))?;
    let width = int_in(o.get("width"), 1, THUMB_MAX_SIDE)?;
    let height = int_in(o.get("height"), 1, THUMB_MAX_SIDE)?;
    let mut out = Map::new();
    out.insert("mime".into(), mime.into());
    out.insert("width".into(), width.into());
    out.insert("height".into(), height.into());
    // JS: `v.attachment_id !== undefined` — a present JSON null counts as present.
    let has_attachment = o.contains_key("attachment_id") || o.contains_key("file_key_b64");
    if let Some(inline) = o.get("inline_b64").and_then(Value::as_str) {
        if has_attachment { return None; } // exactly one source
        let n = base64_decoded_length(inline)? as i64;
        if !(16..=THUMB_INLINE_MAX_BYTES).contains(&n) { return None; }
        out.insert("inline_b64".into(), inline.into());
        // `designed` (2026-11-24, always a thumbnail): the sender drew this picture (no picture of the page / video existed).
        if o.get("designed") == Some(&Value::Bool(true)) { out.insert("designed".into(), true.into()); }
        return Some(Value::Object(out));
    }
    let id = o.get("attachment_id").and_then(Value::as_str).filter(|s| is_uuid(s))?;
    let key = o.get("file_key_b64").and_then(Value::as_str).filter(|s| is_key_b64(s))?;
    let nonce = o.get("file_nonce_b64").and_then(Value::as_str).filter(|s| is_nonce_b64(s))?;
    let byte_size = int_in(o.get("byte_size"), 1, THUMB_MAX_BYTES)?;
    out.insert("attachment_id".into(), id.to_lowercase().into());
    out.insert("file_key_b64".into(), key.into());
    out.insert("file_nonce_b64".into(), nonce.into());
    out.insert("byte_size".into(), byte_size.into());
    if o.get("designed") == Some(&Value::Bool(true)) { out.insert("designed".into(), true.into()); }
    Some(Value::Object(out))
}

/// A JS number as `JSON.stringify` writes it: whole numbers without a fraction.
fn js_number(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 { Value::from(f as i64) } else { serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null) }
}

fn sanitize_media(v: Option<&Value>) -> Option<Value> {
    let o = v?.as_object()?;
    let url = safe_https_url(o.get("url"))?;
    let mime = o.get("mime").and_then(Value::as_str).filter(|m| MEDIA_MIMES.contains(m))?;
    let mut out = Map::new();
    out.insert("url".into(), url.into());
    out.insert("mime".into(), mime.into());
    if let (Some(w), Some(h)) = (int_in(o.get("width"), 1, 16384), int_in(o.get("height"), 1, 16384)) {
        out.insert("width".into(), w.into());
        out.insert("height".into(), h.into());
    }
    if let Some(d) = o.get("duration_s").and_then(Value::as_f64).filter(|d| d.is_finite() && *d > 0.0 && *d <= 86400.0) {
        // Math.round(d * 100) / 100 (Math.round rounds .5 up).
        out.insert("duration_s".into(), js_number((d * 100.0 + 0.5).floor() / 100.0));
    }
    let video = mime.starts_with("video/");
    if o.get("loop") == Some(&Value::Bool(true)) && video { out.insert("loop".into(), true.into()); }
    if o.get("no_audio") == Some(&Value::Bool(true)) && video { out.insert("no_audio".into(), true.into()); }
    // 2026-11-24 (desktop embeds-media-everywhere): an animated picture, and the sender's encrypted COPY of the file.
    if o.get("animated") == Some(&Value::Bool(true)) && mime.starts_with("image/") { out.insert("animated".into(), true.into()); }
    if let Some(f) = sanitize_media_file(o.get("file"), mime) { out.insert("file".into(), f); }
    Some(Value::Object(out))
}

/// Desktop `LINK_EMBED_MEDIA_COPY_MAX_BYTES`: the sender attaches a copy of an expiring link's media up to these sizes.
pub const MEDIA_COPY_MAX_IMAGE: i64 = 8 * 1024 * 1024;
pub const MEDIA_COPY_MAX_VIDEO: i64 = 25 * 1024 * 1024;

/// Desktop `linkEmbedCopyCap`: image/* (GIF and WebP included) 8 MiB, anything else (video) 25 MiB.
pub fn media_copy_cap(mime: &str) -> i64 { if mime.starts_with("image/") { MEDIA_COPY_MAX_IMAGE } else { MEDIA_COPY_MAX_VIDEO } }

/// Desktop `sanitizeMediaFile`: the copy's attachment reference, within the cap for its media type.
pub fn sanitize_media_file(v: Option<&Value>, mime: &str) -> Option<Value> {
    let o = v?.as_object()?;
    let id = o.get("attachment_id").and_then(Value::as_str).filter(|s| is_uuid(s))?;
    let key = o.get("file_key_b64").and_then(Value::as_str).filter(|s| is_key_b64(s))?;
    let nonce = o.get("file_nonce_b64").and_then(Value::as_str).filter(|s| is_nonce_b64(s))?;
    let byte_size = int_in(o.get("byte_size"), 1, media_copy_cap(mime))?;
    let mut out = Map::new();
    out.insert("attachment_id".into(), id.to_lowercase().into());
    out.insert("file_key_b64".into(), key.into());
    out.insert("file_nonce_b64".into(), nonce.into());
    out.insert("byte_size".into(), byte_size.into());
    Some(Value::Object(out))
}

/// Desktop `isLinkEmbedPlayerId`: the id's SHAPE for a provider (readers also match it to the visible link).
pub fn is_player_id(provider: &str, id: &str) -> bool {
    let all = |s: &str, f: fn(char) -> bool| s.chars().all(f);
    match provider {
        "youtube" => id.len() == 11 && all(id, |c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "twitch" => {
            if let Some(s) = id.strip_prefix("clip:") { (3..=100).contains(&s.len()) && all(s, |c| c.is_ascii_alphanumeric() || c == '_' || c == '-') }
            else if let Some(s) = id.strip_prefix("video:") { (1..=15).contains(&s.len()) && all(s, |c| c.is_ascii_digit()) }
            else if let Some(s) = id.strip_prefix("channel:") { (1..=25).contains(&s.len()) && all(s, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') }
            else { false }
        }
        "tiktok" => (10..=25).contains(&id.len()) && all(id, |c| c.is_ascii_digit()),
        _ => false,
    }
}

fn sanitize_player(v: Option<&Value>) -> Option<Value> {
    let o = v?.as_object()?;
    let provider = o.get("provider").and_then(Value::as_str).filter(|p| PLAYER_PROVIDERS.contains(p))?;
    let id = o.get("id").and_then(Value::as_str).filter(|id| is_player_id(provider, id))?;
    let mut out = Map::new();
    out.insert("provider".into(), provider.into());
    out.insert("id".into(), id.into());
    if provider == "youtube" {
        if let Some(s) = int_in(o.get("start_s"), 1, 86400) { out.insert("start_s".into(), s.into()); }
    }
    Some(Value::Object(out))
}

/// Days since 1970-01-01 for a proleptic Gregorian date (month 1-12; day may overflow, as `Date.parse` lets it).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `Date.parse` of the strict shape `YYYY-MM-DDTHH:MM(:SS(.f{1,3})?)?Z`, in ms (V8's ranges: day 1-31 rolling
/// over, hour 24 only as 24:00:00.000).
fn parse_instant_ms(v: &str) -> Option<i64> {
    let b = v.as_bytes();
    let digits = |r: std::ops::Range<usize>| -> Option<i64> { let s = b.get(r)?; s.iter().all(u8::is_ascii_digit).then(|| s.iter().fold(0i64, |a, c| a * 10 + (c - b'0') as i64)) };
    if b.len() < 17 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || *b.last()? != b'Z' { return None; }
    let (y, mo, d, h, mi) = (digits(0..4)?, digits(5..7)?, digits(8..10)?, digits(11..13)?, digits(14..16)?);
    let rest = &v[16..v.len() - 1];
    let (sec, ms) = if rest.is_empty() { (0, 0) } else {
        let r = rest.strip_prefix(':')?;
        let (s, f) = match r.split_once('.') { Some((s, f)) => (s, Some(f)), None => (r, None) };
        if s.len() != 2 || !s.bytes().all(|c| c.is_ascii_digit()) { return None; }
        let ms = match f {
            None => 0,
            Some(f) if (1..=3).contains(&f.len()) && f.bytes().all(|c| c.is_ascii_digit()) => format!("{f:0<3}").parse::<i64>().ok()?,
            _ => return None,
        };
        (s.parse::<i64>().ok()?, ms)
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || mi > 59 || sec > 59 { return None; }
    if h > 24 || (h == 24 && (mi != 0 || sec != 0 || ms != 0)) { return None; }
    Some(days_from_civil(y, mo, d) * 86_400_000 + h * 3_600_000 + mi * 60_000 + sec * 1000 + ms)
}

/// `new Date(ms).toISOString()` with a `.000Z` tail shortened to `Z`.
fn iso_of_ms(ms: i64) -> String {
    let (days, rem) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (y, m, d) = civil_from_days(days);
    let (h, mi, s, f) = (rem / 3_600_000, rem / 60_000 % 60, rem / 1000 % 60, rem % 1000);
    if f == 0 { format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z") } else { format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{f:03}Z") }
}

/// Desktop `sanitizeInstant`: an ISO-8601 UTC instant between 2005 and a day from `now_ms`, re-serialised.
pub fn sanitize_instant(v: Option<&Value>, now_ms: i64) -> Option<String> {
    let s = v?.as_str()?;
    if s.len() > 40 { return None; }
    let t = parse_instant_ms(s)?;
    if t < days_from_civil(2005, 1, 1) * 86_400_000 || t > now_ms + 86_400_000 { return None; }
    Some(iso_of_ms(t))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Desktop `sanitizeLinkEmbed`: one embed, cleaned; None when unusable. Does NOT check the URL against the text.
pub fn sanitize_link_embed(v: &Value) -> Option<Value> { sanitize_link_embed_at(v, now_ms()) }

pub fn sanitize_link_embed_at(v: &Value, now: i64) -> Option<Value> {
    let o = v.as_object()?;
    let url = o.get("url").and_then(Value::as_str).filter(|u| !u.is_empty() && u.encode_utf16().count() <= 2048)?;
    let kind = o.get("kind").and_then(Value::as_str).filter(|k| KINDS.contains(k))?;
    let mut out = Map::new();
    out.insert("url".into(), url.into());
    out.insert("kind".into(), kind.into());
    let put_text = |out: &mut Map<String, Value>, k: &str, max: usize| if let Some(t) = clean_embed_text(o.get(k), max) { out.insert(k.into(), t.into()); };
    put_text(&mut out, "site", field_max::SITE);
    put_text(&mut out, "title", field_max::TITLE);
    put_text(&mut out, "description", field_max::DESCRIPTION);
    put_text(&mut out, "author", field_max::AUTHOR);
    put_text(&mut out, "tag", field_max::TAG);
    if let Some(c) = normalize_color(o.get("color")) { out.insert("color".into(), c.into()); }
    if let Some(t) = sanitize_embed_image(o.get("thumb")) { out.insert("thumb".into(), t); }
    if o.get("image_large") == Some(&Value::Bool(true)) { out.insert("image_large".into(), true.into()); }
    if matches!(kind, "video" | "image" | "post") {
        if let Some(m) = sanitize_media(o.get("media")) { out.insert("media".into(), m); }
    }
    if kind == "player" {
        out.insert("player".into(), sanitize_player(o.get("player"))?);
    }
    if kind == "post" {
        // A post's text is longer than a card's description (replaced in place: JS keeps the key's position).
        match clean_embed_text(o.get("description"), field_max::POST_TEXT) {
            Some(t) => { out.insert("description".into(), t.into()); }
            None => { out.shift_remove("description"); }
        }
        if let Some(arr) = o.get("images").and_then(Value::as_array) {
            let imgs: Vec<Value> = arr.iter().take(8).filter_map(|i| sanitize_embed_image(Some(i))).take(MAX_IMAGES).collect();
            if !imgs.is_empty() { out.insert("images".into(), Value::Array(imgs)); }
        }
        if o.get("nsfw") == Some(&Value::Bool(true)) { out.insert("nsfw".into(), true.into()); }
        if o.get("spoiler") == Some(&Value::Bool(true)) { out.insert("spoiler".into(), true.into()); }
        if let Some(s) = int_in(o.get("score"), -1_000_000_000, 1_000_000_000) { out.insert("score".into(), s.into()); }
        if let Some(c) = int_in(o.get("comments"), 0, 1_000_000_000) { out.insert("comments".into(), c.into()); }
    }
    if matches!(kind, "post" | "player" | "card") {
        put_text(&mut out, "author_handle", field_max::HANDLE);
        // (put_text reads the INPUT key; the handle's cap is its own.)
        if let Some(i) = sanitize_embed_image(o.get("author_icon")) { out.insert("author_icon".into(), i); }
        if let Some(at) = sanitize_instant(o.get("published_at"), now) { out.insert("published_at".into(), at.into()); }
    }
    // A card with nothing to show is no card. The MINIMAL card (2026-11-23 fixes: a page that gave nothing, a bot wall, an
    // unreachable host) is a `card` with only its `site` (+ the site's icon): readers draw the no-image card with the site,
    // its icon or letter, and the link's path.
    if !["title", "description", "thumb", "media", "player", "images"].iter().any(|k| out.contains_key(*k)) && !(kind == "card" && out.contains_key("site")) { return None; }
    Some(Value::Object(out))
}

fn no_inline(i: &Value) -> Value {
    let mut i = i.clone();
    if let Some(o) = i.as_object_mut() {
        if o.get("inline_b64").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) { o.insert("inline_b64".into(), "".into()); }
    }
    i
}

/// Desktop `linkEmbedTextBytes`: what the text part of a CLEANED embed costs against [`MAX_JSON_BYTES`].
pub fn link_embed_text_bytes(e: &Value) -> usize {
    let mut t = e.clone();
    if let Some(o) = t.as_object_mut() {
        for k in ["thumb", "author_icon"] { if let Some(i) = o.get(k).map(no_inline) { o.insert(k.into(), i); } }
        if let Some(Value::Array(a)) = o.get("images").cloned() { o.insert("images".into(), Value::Array(a.iter().map(no_inline).collect())); }
    }
    serde_json::to_string(&t).map(|s| s.len()).unwrap_or(usize::MAX)
}

/// Desktop `sanitizeLinkEmbeds`: the embeds a reader may draw — cleaned, at most [`MAX_PER_MESSAGE`], each
/// tied to a link the reader found in the text itself (`text_urls`), one per URL, in the sender's order,
/// within the byte cap. Never panics.
pub fn sanitize_link_embeds(raw: Option<&Value>, text_urls: &[String]) -> Vec<Value> {
    sanitize_link_embeds_at(raw, text_urls, now_ms())
}

pub fn sanitize_link_embeds_at(raw: Option<&Value>, text_urls: &[String], now: i64) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else { return vec![] };
    if arr.is_empty() || text_urls.is_empty() { return vec![]; }
    let mut seen: Vec<&str> = Vec::new();
    let mut out: Vec<Value> = Vec::new();
    let mut bytes = 0usize;
    for item in arr.iter().take(16) {
        if out.len() >= MAX_PER_MESSAGE { break; }
        let Some(e) = sanitize_link_embed_at(item, now) else { continue };
        let url = e["url"].as_str().unwrap_or_default();
        if !text_urls.iter().any(|u| u == url) || seen.contains(&url) { continue; }
        let cost = link_embed_text_bytes(&e);
        if bytes + cost > MAX_JSON_BYTES { break; }
        bytes += cost;
        let u = text_urls.iter().find(|u| *u == url).map(String::as_str).unwrap_or_default();
        seen.push(u);
        out.push(e);
    }
    out
}

/// The embeds a reader draws for a message's content: `sanitize_link_embeds(content.embeds, embedUrlsOf(text))`.
pub fn embeds_of_content(content: &Value) -> Vec<Value> {
    let Some(raw) = content.get("embeds").filter(|e| e.as_array().is_some_and(|a| !a.is_empty())) else { return vec![] };
    let text = content.get("text").and_then(Value::as_str).unwrap_or_default();
    sanitize_link_embeds(Some(raw), &crate::format::plain::embed_urls_of(text))
}

/// Desktop `withEditEmbeds`: an array on the edit replaces the original's (empty = none), `null` removes them,
/// an edit without the field keeps the original's, anything else is ignored. Readers re-validate against the
/// NEW text when drawing.
pub fn with_edit(content: &mut Value, edit: &Value) {
    let Some(e) = edit.as_object().and_then(|o| o.get("embeds")) else { return };
    let Some(o) = content.as_object_mut() else { return };
    match e {
        Value::Array(a) if !a.is_empty() => { o.insert("embeds".into(), Value::Array(a.iter().take(16).cloned().collect())); }
        Value::Array(_) | Value::Null => { o.shift_remove("embeds"); }
        _ => {}
    }
}

/// Desktop `stableJson`: key-sorted JSON (stable for comparing two message contents), depth-bounded.
fn stable_json(v: &Value, depth: usize) -> String {
    if depth > 12 { return "null".into(); }
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(|x| stable_json(x, depth + 1)).collect::<Vec<_>>().join(",")),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16())); // JS sort(): UTF-16 code unit order
            format!("{{{}}}", keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), stable_json(&o[k.as_str()], depth + 1))).collect::<Vec<_>>().join(","))
        }
        other => other.to_string(),
    }
}

/// Desktop `isEmbedsOnlyEdit`: did `edit` (applied to a message whose content was `before`, giving `after`) only ADD or fill
/// in link previews? True only when the edit says so (`embeds_only: true`), nothing but `embeds` changed, and every preview
/// `before` had (by URL) is still in `after`. Readers then do not mark the message "(edited)"; every other edit is marked.
pub fn is_embeds_only_edit(before: &Value, after: &Value, edit: &Value) -> bool {
    let (Some(e), Some(b), Some(a)) = (edit.as_object(), before.as_object(), after.as_object()) else { return false };
    if e.get("embeds_only") != Some(&Value::Bool(true)) { return false; }
    let rest = |c: &Map<String, Value>| { let mut o = c.clone(); o.shift_remove("embeds"); stable_json(&Value::Object(o), 0) };
    if rest(b) != rest(a) { return false; }
    let urls = |c: &Map<String, Value>| -> Vec<String> {
        c.get("embeds").and_then(Value::as_array).map(|x| x.iter().take(16).filter_map(|e| e.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()).map(str::to_owned)).collect()).unwrap_or_default()
    };
    let had = urls(b);
    let has = urls(a);
    if has.is_empty() { return false; }
    had.iter().all(|u| has.contains(u))
}

/// Store an applied edit: unmarked when it is an embeds-only edit (`is_embeds_only_edit(before, after, edit)`: a late link
/// preview), else the ordinary [`cl_store::repo::apply_edit`] that marks the message "(edited)". Every path that applies a
/// received or own edit goes through here (desktop: dmInbound, channelHistoryMerge, both live paths).
#[allow(clippy::too_many_arguments)]
pub fn store_edit(c: &cl_store::rusqlite::Connection, conversation_id: &str, target_id: &str, author: &str, before_json: &str, after: &Value, body: &str, edit: &Value, at: &str) -> cl_store::Result<bool> {
    let before: Value = serde_json::from_str(before_json).unwrap_or(Value::Null);
    if is_embeds_only_edit(&before, after, edit) {
        cl_store::repo::apply_edit_unmarked(c, conversation_id, target_id, author, &after.to_string(), body)
    } else {
        cl_store::repo::apply_edit(c, conversation_id, target_id, author, &after.to_string(), body, at)
    }
}

/// Desktop `linkPathLabel` (webCardStyle.ts): the minimal card's "/news/articles/cr89…" — path + query, `decodeURI`d for
/// reading, plain text (no control / bidi characters), at most 90 characters; the bare root has none.
pub fn link_path_label(u: &str) -> String {
    let Ok(x) = url::Url::parse(u) else { return String::new() };
    if !x.has_host() && x.cannot_be_a_base() { return String::new(); }
    let raw = format!("{}{}", x.path(), x.query().map(|q| format!("?{q}")).unwrap_or_default());
    let p = decode_uri(&raw).unwrap_or(raw);
    if p == "/" || p.is_empty() { return String::new(); }
    clean_embed_text(Some(&Value::String(p)), 90).unwrap_or_default()
}

/// JS `decodeURI`: %XX sequences decoded as UTF-8 except those that decode to a reserved character (`;/?:@&=+$,#`), which stay
/// escaped; malformed = None (the caller keeps the encoded form, as desktop does on the throw).
fn decode_uri(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' { out.push(b[i]); i += 1; continue; }
        let byte = |j: usize| -> Option<u8> { if j + 2 < b.len() + 0 && b.get(j) == Some(&b'%') { Some(hex(*b.get(j + 1)?)? << 4 | hex(*b.get(j + 2)?)?) } else { None } };
        let first = byte(i)?;
        if first < 0x80 {
            if b";/?:@&=+$,#".contains(&first) { out.extend_from_slice(&b[i..i + 3]); } else { out.push(first); }
            i += 3;
            continue;
        }
        let n = if first & 0xE0 == 0xC0 { 2 } else if first & 0xF0 == 0xE0 { 3 } else if first & 0xF8 == 0xF0 { 4 } else { return None };
        let mut seq = vec![first];
        for k in 1..n { let c = byte(i + 3 * k)?; if c & 0xC0 != 0x80 { return None; } seq.push(c); }
        let ch = std::str::from_utf8(&seq).ok()?;
        out.extend_from_slice(ch.as_bytes());
        i += 3 * n;
    }
    String::from_utf8(out).ok()
}

/// Desktop `siteLetter`: the first letter or digit of the site ("www.bbc.com" → B, "8bit.io" → 8), upper-cased; else "•".
pub fn site_letter(label: &str) -> String {
    let t = label.trim_matches(js_space);
    let t = if t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("www.")) { &t[4..] } else { t };
    t.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "•".into())
}

/// Desktop `linkEmbedAttachmentIds`: the pictures' attachment ids (retention sweeps, pins, reports).
pub fn attachment_ids(embeds: Option<&Value>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let Some(arr) = embeds.and_then(Value::as_array) else { return ids };
    for e in arr.iter().take(16) {
        let Some(o) = e.as_object() else { continue };
        let mut pics: Vec<Option<&Value>> = vec![o.get("thumb"), o.get("author_icon")];
        if let Some(a) = o.get("images").and_then(Value::as_array) { pics.extend(a.iter().take(8).map(Some)); }
        for p in pics {
            if let Some(id) = sanitize_embed_image(p).and_then(|t| t.get("attachment_id").and_then(Value::as_str).map(str::to_owned)) {
                if !ids.contains(&id) { ids.push(id); }
            }
        }
        // The sender's copy of the media (an expiring link).
        if let Some(m) = o.get("media").and_then(Value::as_object) {
            if let Some(id) = m.get("mime").and_then(Value::as_str).and_then(|mime| sanitize_media_file(m.get("file"), mime)).and_then(|f| f.get("attachment_id").and_then(Value::as_str).map(str::to_owned)) {
                if !ids.contains(&id) { ids.push(id); }
            }
        }
    }
    ids
}

/// Desktop `linkEmbedsReportText`: the embeds as plain text for a REPORT and for message franking.
/// Deterministic: only validated fields, in a fixed order.
pub fn report_text(embeds: &[Value]) -> String {
    embeds.iter().map(|e| {
        let s = |k: &str| e.get(k).and_then(Value::as_str);
        let mut lines = vec![format!("[Link preview: {}]", s("url").unwrap_or_default())];
        for (label, k) in [("Site", "site"), ("Title", "title"), ("Description", "description"), ("Author", "author"), ("Handle", "author_handle"), ("Posted", "published_at"), ("Tag", "tag")] {
            if let Some(v) = s(k) { lines.push(format!("{label}: {v}")); }
        }
        if e.get("nsfw") == Some(&Value::Bool(true)) { lines.push("Marked: adult".into()); }
        if e.get("spoiler") == Some(&Value::Bool(true)) { lines.push("Marked: spoiler".into()); }
        if let Some(u) = e.get("media").and_then(|m| m.get("url")).and_then(Value::as_str) { lines.push(format!("Video: {u}")); }
        // Only on messages that carry a copy (older reports recompute unchanged).
        if let Some(id) = e.get("media").and_then(|m| m.get("file")).and_then(|f| f.get("attachment_id")).and_then(Value::as_str) { lines.push(format!("Media copy: attachment {id}")); }
        if let Some(p) = e.get("player") {
            lines.push(format!("Player: {} {}", p.get("provider").and_then(Value::as_str).unwrap_or_default(), p.get("id").and_then(Value::as_str).unwrap_or_default()));
        }
        let pic = |lines: &mut Vec<String>, label: &str, i: &Value| {
            let src = i.get("attachment_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(|a| format!("attachment {a}")).unwrap_or_else(|| "inline".into());
            lines.push(format!("{label}: {src}"));
        };
        if let Some(t) = e.get("thumb") { pic(&mut lines, "Picture", t); }
        if let Some(t) = e.get("author_icon") { pic(&mut lines, "Author picture", t); }
        if let Some(a) = e.get("images").and_then(Value::as_array) { for (n, i) in a.iter().enumerate() { pic(&mut lines, &format!("Image {}", n + 1), i); } }
        lines.join("\n")
    }).collect::<Vec<_>>().join("\n\n")
}

/// Desktop franking `textWithEmbeds`: the committed / reported body of a text message — the text, plus the
/// report text of the embeds a reader would draw. No valid embeds: the bare text.
pub fn text_with_embeds(text: &str, embeds: Option<&Value>) -> String {
    if !embeds.and_then(Value::as_array).is_some_and(|a| !a.is_empty()) { return text.to_owned(); }
    let valid = sanitize_link_embeds(embeds, &crate::format::plain::embed_urls_of(text));
    if valid.is_empty() { text.to_owned() } else { format!("{text}\n\n{}", report_text(&valid)) }
}

/// Register [`text_with_embeds`] as cl-crypto's franking body hook (cl-crypto cannot see the link finder).
/// Idempotent; called by the engine on start and by every franking caller in this crate.
pub fn install_franking_hook() {
    cl_crypto::franking::set_text_body_hook(text_with_embeds);
}

/// Desktop `sniffImageMime` = the declared thumbnail type? (PNG / JPEG / WebP magic bytes.)
pub fn image_magic_matches(mime: &str, b: &[u8]) -> bool {
    let sniff = if b.len() >= 8 && b[..8] == [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a] { "image/png" }
        else if b.len() >= 3 && b[..3] == [0xff, 0xd8, 0xff] { "image/jpeg" }
        else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { "image/webp" }
        else if b.len() >= 6 && &b[..4] == b"GIF8" { "image/gif" }
        else { return false };
    sniff == mime
}

/// "Remove embed" (desktop): the `embeds` an edit carries after dropping the one for `url` — the message's
/// CURRENT valid embeds minus that one (an empty list removes the field on every reader).
pub fn without_embed(content: &Value, url: &str) -> Vec<Value> {
    embeds_of_content(content).into_iter().filter(|e| e.get("url").and_then(Value::as_str) != Some(url)).collect()
}

#[cfg(test)]
#[path = "link_embeds_tests.rs"]
mod tests;
