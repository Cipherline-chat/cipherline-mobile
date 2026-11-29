//! Display names — packages/shared/display-name.ts (monorepo branch `staging-int-2026-11-16`,
//! from `channel-names-emoji-punctuation`). The rule for the free-form "what is this called"
//! strings a server member types. Here it backs the channel-list DIVIDER label (channel-layout.ts
//! `dividerLabelError`: this rule capped at 32 graphemes AND 32 code points); the API refuses
//! (400) anything it rejects, so this mirror is UX only.
//!
//! ALLOWED: letters (\p{L}), marks (\p{M}), numbers (\p{N}), punctuation (\p{P}), symbols incl.
//! emoji (\p{S}) and U+0020; emoji sequences (skin tones, flags, keycaps, VS15/VS16, ZWJ and tag
//! sequences). REJECTED: control / separator characters, every other format character (bidi,
//! zero-width, soft hyphen …) — ZWJ only between pictographs, tags only as a closed tag sequence
//! on a pictograph —, non-ASCII spaces and blank-looking fillers, unassigned / private-use code
//! points (an unassigned one that is a pictograph passes), leading / trailing space, more than 3
//! marks on a base or a mark with no base, nothing visible, too long (graphemes, plus a hard cap
//! of 4 UTF-16 units per grapheme of the maximum).
use regex::Regex;
use std::sync::OnceLock;
use unicode_segmentation::UnicodeSegmentation;

/// Combining marks allowed on a single base character.
pub const MAX_MARKS_PER_BASE: usize = 3;
/// Hard UTF-16 code-unit allowance per grapheme of the field's maximum.
pub const DISPLAY_NAME_MAX_UNITS_PER_GRAPHEME: usize = 4;
/// Channel and category names: at most this many grapheme clusters.
pub const CHANNEL_NAME_MAX_GRAPHEMES: usize = 50;

const ZWJ: u32 = 0x200d;
const VS15: u32 = 0xfe0e;
const VS16: u32 = 0xfe0f;
const TAG_FIRST: u32 = 0xe0020;
const TAG_LAST: u32 = 0xe007e;
const TAG_CANCEL: u32 = 0xe007f;
const FILLERS: [u32; 7] = [0x115f, 0x1160, 0x17b4, 0x17b5, 0x2800, 0x3164, 0xffa0];

struct Res {
    cc: Regex,
    cf: Regex,
    co: Regex,
    cn: Regex,
    pict: Regex,
    mark: Regex,
    zs: Regex,
    zl_zp: Regex,
    visible: Regex,
    allowed: Regex,
}

fn res() -> &'static Res {
    static R: OnceLock<Res> = OnceLock::new();
    R.get_or_init(|| {
        let r = |p: &str| Regex::new(p).expect("display-name regex");
        Res {
            cc: r(r"^\p{Cc}$"),
            cf: r(r"^\p{Cf}$"),
            co: r(r"^\p{Co}$"),
            cn: r(r"^\p{Cn}$"),
            pict: r(r"^\p{Extended_Pictographic}$"),
            mark: r(r"^\p{M}$"),
            zs: r(r"^\p{Zs}$"),
            zl_zp: r(r"^[\p{Zl}\p{Zp}]$"),
            visible: r(r"^[\p{L}\p{N}\p{P}\p{S}]$"),
            allowed: r(r"^[\p{L}\p{M}\p{N}\p{P}\p{S} ]$"),
        }
    })
}

fn is(re: &Regex, cp: u32) -> bool {
    char::from_u32(cp).is_some_and(|c| {
        let mut b = [0u8; 4];
        re.is_match(c.encode_utf8(&mut b))
    })
}

fn is_pict(cp: u32) -> bool { is(&res().pict, cp) }
fn is_skin_tone(cp: u32) -> bool { (0x1f3fb..=0x1f3ff).contains(&cp) }
fn is_tag(cp: u32) -> bool { (TAG_FIRST..=TAG_LAST).contains(&cp) }

/// May a ZWJ sit between `prev` and `next`? Only inside an emoji sequence.
fn zwj_joins(prev: Option<u32>, next: Option<u32>) -> bool {
    match (prev, next) {
        (Some(p), Some(n)) => (is_pict(p) || is_skin_tone(p) || p == VS16) && is_pict(n),
        _ => false,
    }
}

/// UTF-16 length (JS `string.length`).
pub fn utf16_len(s: &str) -> usize { s.encode_utf16().count() }

/// Number of grapheme clusters (Intl.Segmenter granularity "grapheme").
pub fn grapheme_len(s: &str) -> usize { s.graphemes(true).count() }

/// JS `String.prototype.trim`: Unicode White_Space plus U+FEFF.
pub fn js_trim(s: &str) -> &str { s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}') }

/// `displayNameError`: a short user-facing reason, or None when the name is fine. Does NOT trim.
pub fn display_name_error(raw: &str, max_graphemes: usize, min_graphemes: usize) -> Option<String> {
    let r = res();
    if utf16_len(raw) > max_graphemes * DISPLAY_NAME_MAX_UNITS_PER_GRAPHEME {
        return Some(format!("Keep it to {max_graphemes} characters"));
    }
    if raw.is_empty() || js_trim(raw).is_empty() { return Some("Enter a name".into()); }
    if raw != js_trim(raw) { return Some("A name cannot start or end with a space".into()); }

    let cps: Vec<u32> = raw.chars().map(|c| c as u32).collect();
    let mut prev_base: Option<u32> = None;
    let mut marks = 0usize;
    let mut tag_run = false;
    for i in 0..cps.len() {
        let c = cps[i];
        let prev = if i > 0 { Some(cps[i - 1]) } else { None };
        if tag_run && !is_tag(c) && c != TAG_CANCEL { return Some("Names cannot contain hidden characters".into()); }
        if c == 0x20 { prev_base = Some(c); marks = 0; continue; }
        if c == ZWJ {
            if !zwj_joins(prev, cps.get(i + 1).copied()) { return Some("Names cannot contain hidden joiner characters outside an emoji".into()); }
            marks = 0;
            continue;
        }
        if is_tag(c) {
            if !(tag_run || prev.is_some_and(is_pict)) { return Some("Names cannot contain hidden characters".into()); }
            tag_run = true;
            continue;
        }
        if c == TAG_CANCEL {
            if !tag_run { return Some("Names cannot contain hidden characters".into()); }
            tag_run = false;
            continue;
        }
        if c == VS15 || c == VS16 {
            if prev_base.is_none() || prev_base == Some(0x20) || prev.is_some_and(|p| p == VS15 || p == VS16) {
                return Some("Names cannot contain stray variation selectors".into());
            }
            continue;
        }
        if is(&r.cc, c) || is(&r.zl_zp, c) { return Some("Names cannot contain line breaks or control characters".into()); }
        if is(&r.cf, c) { return Some("Names cannot contain hidden or direction-control characters".into()); }
        if is(&r.co, c) { return Some("Names contain characters that are not allowed".into()); }
        if is(&r.cn, c) && !is_pict(c) { return Some("Names contain characters that are not allowed".into()); }
        if is(&r.zs, c) { return Some("Use regular spaces only".into()); }
        if FILLERS.contains(&c) { return Some("Names cannot contain blank-looking characters".into()); }
        if is(&r.mark, c) {
            if prev_base.is_none() || prev_base == Some(0x20) { return Some("Names cannot start a word with a combining mark".into()); }
            marks += 1;
            if marks > MAX_MARKS_PER_BASE { return Some("Too many stacked accents or marks".into()); }
            continue;
        }
        if !is(&r.allowed, c) && !(is(&r.cn, c) && is_pict(c)) { return Some("Names contain characters that are not allowed".into()); }
        prev_base = Some(c);
        marks = 0;
    }
    if tag_run { return Some("Names cannot contain hidden characters".into()); }
    if !cps.iter().any(|&c| is(&r.visible, c)) { return Some("Enter a name".into()); }
    let n = grapheme_len(raw);
    if n < min_graphemes.max(1) {
        return Some(if min_graphemes <= 1 { "Enter a name".into() } else { format!("Use at least {min_graphemes} characters") });
    }
    if n > max_graphemes { return Some(format!("Keep it to {max_graphemes} characters")); }
    None
}

/// Channel / category name rule (`channelNameError`).
pub fn channel_name_error(raw: &str) -> Option<String> {
    display_name_error(raw, CHANNEL_NAME_MAX_GRAPHEMES, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str, max: usize) -> bool { display_name_error(s, max, 1).is_none() }

    #[test]
    fn letters_any_script_punctuation_and_emoji_sequences_pass() {
        for s in ["Community", "Café & Co.", "日本語", "Crafting ✂️", "👨\u{200D}👩\u{200D}👧", "🇺🇸 flags", "1\u{FE0F}\u{20E3} keycap", "👍🏽",
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}", "Q&A: 3D-printing (v2)"] {
            assert!(ok(s, 32), "{s:?}: {:?}", display_name_error(s, 32, 1));
        }
    }

    #[test]
    fn hidden_control_and_blank_characters_are_refused() {
        let cases = [
            ("a\nb", "line breaks"), ("a\u{202E}b", "hidden or direction"), ("a\u{200B}b", "hidden or direction"),
            ("a\u{200D}b", "joiner"), ("a\u{00A0}b", "regular spaces"), ("\u{3164}", "blank-looking"), ("a\u{3164}", "blank-looking"),
            (" lead", "start or end"), ("trail ", "start or end"), ("", "Enter a name"), ("   ", "Enter a name"),
            ("\u{0301}a", "combining mark"), ("a\u{0301}\u{0302}\u{0303}\u{0304}", "stacked"), ("a\u{E0067}", "hidden characters"),
            ("\u{FE0F}x", "variation selectors"), ("a\u{E000}", "not allowed"),
        ];
        for (s, why) in cases {
            let e = display_name_error(s, 32, 1);
            assert!(e.as_deref().is_some_and(|m| m.contains(why)), "{s:?} -> {e:?} (want {why})");
        }
    }

    #[test]
    fn length_counts_graphemes_and_caps_code_units() {
        assert!(ok(&"a".repeat(32), 32));
        assert_eq!(display_name_error(&"a".repeat(33), 32, 1).as_deref(), Some("Keep it to 32 characters"));
        // 32 family emoji = 32 graphemes but 256 UTF-16 units > 128: refused by the cheap guard.
        let fam = "👨\u{200D}👩\u{200D}👧".repeat(32);
        assert_eq!(grapheme_len(&fam), 32);
        assert!(display_name_error(&fam, 32, 1).is_some());
        assert_eq!(js_trim("\u{feff} x \u{a0}"), "x");
    }
}
