//! What a reaction's `emoji` field may hold. The wire field is a free string, so it is checked at both ends (audit I-04): on receive an
//! invalid one is dropped as an invalid envelope, on send it is refused. Before this a peer could store, draw as a chip and put into a
//! banner (`Reacted <emoji> to: ...`) a string of any length or text, bidi controls included.
//!
//! Valid keys are exactly what the pickers produce:
//! - ONE emoji grapheme cluster (a flag, a ZWJ family, a skin-toned hand, a keycap) of at most [`MAX_EMOJI_BYTES`] bytes, containing a
//!   non-ASCII character (a lone letter or digit is not an emoji);
//! - a custom emoji: `:name:`, `<:name:id>`, `<a:name:id>`, `name:id` or a bare `name`, each part `[A-Za-z0-9_+-]` and at most
//!   [`MAX_NAME_CHARS`] long (the shapes `reaction_rule::emoji_for_banner` already reads).
use unicode_segmentation::UnicodeSegmentation;

/// Longest real emoji ZWJ sequence is ~35-40 bytes (a skin-toned kiss between two people is 35); 64 leaves headroom, still bounded.
pub const MAX_EMOJI_BYTES: usize = 64;
pub const MAX_NAME_CHARS: usize = 64;
/// Hard ceiling on the whole field, checked before any parsing.
pub const MAX_KEY_BYTES: usize = 200;

/// A custom emoji NAME: desktop's personal-emoji rule is `[^:<>\s]{1,64}` (server names are narrower), so any non-space, non-delimiter text.
fn name_ok(p: &str) -> bool {
    !p.is_empty() && p.chars().count() <= MAX_NAME_CHARS && p.chars().all(|c| !matches!(c, ':' | '<' | '>') && !c.is_whitespace() && !crate::invisible::is_invisible(c, false))
}

/// A custom emoji ID: personal `p_` + 32 hex, a server emoji's UUID, or an imported local id.
fn id_ok(p: &str) -> bool {
    !p.is_empty() && p.chars().count() <= MAX_NAME_CHARS && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

fn custom_ok(t: &str) -> bool {
    let inner = t.strip_prefix('<').and_then(|x| x.strip_suffix('>')).unwrap_or(t);
    let inner = inner.strip_prefix('a').filter(|x| x.starts_with(':')).unwrap_or(inner);
    let parts: Vec<&str> = inner.split(':').collect();
    match parts.as_slice() {
        // A bare word (no colon, no brackets) must be a plain ASCII shortcode, else "👍👍" would pass as a "name".
        [name] => name_ok(name) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')),
        ["", name, ""] => name_ok(name),
        ["", name, id] => name_ok(name) && id_ok(id),
        [name, id] => name_ok(name) && id_ok(id) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')),
        _ => false,
    }
}

/// Is `emoji` an acceptable reaction key?
pub fn is_valid_reaction_key(emoji: &str) -> bool {
    if emoji.is_empty() || emoji.len() > MAX_KEY_BYTES || emoji != emoji.trim() {
        return false;
    }
    if custom_ok(emoji) {
        return true;
    }
    // A subdivision flag (England, Scotland, Wales) is U+1F3F4 + tag characters U+E0020..E007E + the cancel tag U+E007F, and nothing else
    // may carry tag characters. Strip that exact shape before the invisible check.
    let is_tag = |c: char| ('\u{E0020}'..='\u{E007F}').contains(&c);
    let body: std::borrow::Cow<str> = if emoji.chars().any(is_tag) {
        let Some(tags) = emoji.strip_prefix('\u{1F3F4}') else { return false };
        let Some(tags) = tags.strip_suffix('\u{E007F}') else { return false };
        if tags.is_empty() || !tags.chars().all(|c| ('\u{E0020}'..='\u{E007E}').contains(&c)) {
            return false;
        }
        "\u{1F3F4}".into()
    } else {
        emoji.into()
    };
    // Invisible / control / bidi characters are never part of a key (ZWJ and variation selectors are allowed: they glue emoji sequences).
    if body.chars().any(|c| crate::invisible::is_invisible(c, true)) {
        return false;
    }
    if emoji.len() > MAX_EMOJI_BYTES || emoji.is_ascii() {
        return false;
    }
    let mut g = emoji.graphemes(true);
    g.next().is_some() && g.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_picker_output_is_accepted() {
        for e in ["👍", "❤️", "🎉", "👨\u{200d}👩\u{200d}👧", "👍🏽", "🇺🇸", "1\u{fe0f}\u{20e3}", "#\u{fe0f}\u{20e3}", ":party:", "<:party:123456>", "<a:wave:99>", "party:77", "party", "tada_2", ":+1:"] {
            assert!(is_valid_reaction_key(e), "{e:?}");
        }
    }

    /// Everything desktop's picker, personal emoji, server emoji and the Discord import can send must be accepted (owner: nothing breaks).
    #[test]
    fn every_real_emoji_shape_is_accepted() {
        let real = [
            "👨\u{200d}👩\u{200d}👧\u{200d}👦", "🧑\u{200d}💻", "👩\u{200d}❤\u{fe0f}\u{200d}💋\u{200d}👨", "🧑🏽\u{200d}❤\u{fe0f}\u{200d}💋\u{200d}🧑🏾",
            "👩🏻\u{200d}🤝\u{200d}👨🏿", "🏳\u{fe0f}\u{200d}🌈", "🏴\u{200d}☠\u{fe0f}", "🧑🏿\u{200d}🦽\u{200d}➡\u{fe0f}", "👁\u{fe0f}\u{200d}🗨\u{fe0f}",
            "❤\u{fe0f}", "☺\u{fe0f}", "✌\u{fe0f}", "👍🏽", "🇺🇸", "🇯🇵",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}", // Scotland (tag sequence)
            "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "1\u{fe0f}\u{20e3}", "#\u{fe0f}\u{20e3}", "*\u{fe0f}\u{20e3}", "🔟", "©\u{fe0f}", "™\u{fe0f}", "↔\u{fe0f}", "✔\u{fe0f}", "🫶🏼", "😀",
        ];
        for e in real {
            assert!(is_valid_reaction_key(e), "{:?} ({} bytes)", e, e.len());
            assert!(e.len() <= MAX_EMOJI_BYTES);
        }
        // Personal (`p_` + 32 hex), server (UUID) and imported-id tokens, bare and with the animated prefix.
        let pid = "p_0f3a9c1d2b4e5f60718293a4b5c6d7e8";
        let uuid = "123e4567-e89b-42d3-a456-426614174000";
        for e in [format!("<:pepe:{pid}>"), format!(":pepe:{pid}"), format!("pepe:{pid}"), format!("<:party_parrot:{uuid}>"), format!("<a:wave:{uuid}>"), format!("<:ok:{}>", "9".repeat(20)),
                  "<:\u{e9}t\u{e9}:p_0f3a9c1d2b4e5f60718293a4b5c6d7e8>".to_owned(), ":smile:".to_owned(), "smile".to_owned()] {
            assert!(is_valid_reaction_key(&e), "{e}");
        }
    }

    #[test]
    fn free_text_overlong_and_invisible_keys_are_refused() {
        let long = "a".repeat(100_000);
        let two = "👍👍";
        let phish = "ACCOUNT LOCKED - open https://evil.example to verify";
        for e in ["", " ", " 👍", "👍 ", long.as_str(), two, phish, "👍\u{202e}", "\u{202e}👍", "a\nb", "x y", "\u{200b}", "👍\u{3164}", "👍\u{e0041}", "<:a:b:c:d>", "<:name", ":name", "a b", "7!"] {
            assert!(!is_valid_reaction_key(e), "{:?}", e.chars().take(20).collect::<String>());
        }
        assert!(!is_valid_reaction_key(&"👍".repeat(20)), "one grapheme cluster only");
        assert!(!is_valid_reaction_key(&format!(":{}:", "n".repeat(MAX_NAME_CHARS + 1))));
    }
}
