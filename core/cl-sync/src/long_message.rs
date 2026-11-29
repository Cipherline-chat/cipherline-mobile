//! Long messages — desktop `utils/longMessage.ts` and the composer's character cap
//! (`composerFun.ts` charCounter). Counts are UTF-16 code units, the unit the composer's
//! 100 000 cap and the server use.
//!
//! Past [`LONG_MESSAGE_THRESHOLD`] the chat shows a ~700-character prefix with a footer to
//! expand it inline or open it full screen. The cut ends on a line break if one is near, else a
//! word boundary, and never inside a mention / emoji token or a link (half a link would turn into
//! a different link).

/// A message strictly longer than this collapses. 3 000 itself does not. Owner 2026-11-18: 3 000 (was desktop's
/// 5 000), and no line-count rule — a short message with many lines stays open.
pub const LONG_MESSAGE_THRESHOLD: usize = 3_000;
pub const PREVIEW_CHARS: usize = 700;
const PREVIEW_MIN_CHARS: usize = 420;
const MAX_OVERSHOOT: usize = 300;
const WORDS_PER_MINUTE: usize = 200;
/// The composer's cap (desktop MAX_TEXT_MESSAGE_LENGTH).
pub const MAX_TEXT_LENGTH: usize = 100_000;
/// The counter shows from this fraction of the cap.
const COUNTER_FROM: f64 = 0.9;

pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

pub fn is_long(text: &str) -> bool {
    // Cheap first: a string under the threshold in bytes is under it in UTF-16 units too.
    text.len() > LONG_MESSAGE_THRESHOLD && utf16_len(text) > LONG_MESSAGE_THRESHOLD
}

/// Byte ranges the cut must not fall inside: mention / emoji tokens and links.
fn protected(text: &str) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = crate::text::find_urls(text).into_iter().map(|(s, e, _)| (s, e)).collect();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' && (text[i..].starts_with("<@u:") || text[i..].starts_with("<@r:") || text[i..].starts_with("<:")) {
            if let Some(end) = text[i..].find('>').filter(|&e| e <= 200) {
                spans.push((i, i + end + 1));
                i += end + 1;
                continue;
            }
        }
        for w in ["@everyone", "@here"] {
            if text[i..].starts_with(w) {
                spans.push((i, i + w.len()));
            }
        }
        i += 1;
        while i < b.len() && !text.is_char_boundary(i) {
            i += 1;
        }
    }
    spans
}

/// The byte offset of the `n`th UTF-16 unit (clamped, on a char boundary).
fn byte_at_utf16(text: &str, n: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= n {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

/// The collapsed preview (a prefix of `text`) and how many UTF-16 units it leaves out.
pub fn collapsed_preview(text: &str) -> (String, usize) {
    let total = utf16_len(text);
    if total <= PREVIEW_CHARS {
        return (text.to_owned(), 0);
    }
    let window_end = byte_at_utf16(text, PREVIEW_CHARS + MAX_OVERSHOOT + 4_000);
    let spans = protected(&text[..window_end]);
    let straddling = |pos: usize| spans.iter().filter(|s| s.0 < pos && pos < s.1).min_by_key(|s| s.0).copied();
    let outside = |mut pos: usize| {
        for _ in 0..64 {
            match straddling(pos) {
                Some(s) => pos = s.0,
                None => break,
            }
        }
        pos
    };
    let target = byte_at_utf16(text, PREVIEW_CHARS);
    let min = byte_at_utf16(text, PREVIEW_MIN_CHARS);
    let mut cut = outside(target);
    if cut < min {
        cut = match straddling(target) {
            Some(s) if utf16_len(&text[target..s.1]) <= MAX_OVERSHOOT => s.1,
            _ => target,
        };
    } else {
        if let Some(nl) = text[..cut].rfind('\n').filter(|&nl| nl >= min) {
            cut = nl;
        } else {
            let mut i = cut;
            while i > min {
                let prev = text[..i].chars().next_back().unwrap();
                if prev.is_whitespace() {
                    break;
                }
                i -= prev.len_utf8();
            }
            if i > min {
                cut = i;
            }
        }
        cut = outside(cut);
    }
    let preview = text[..cut].trim_end().to_owned();
    let hidden = total - utf16_len(&preview);
    (preview, hidden)
}

pub fn word_count(text: &str) -> usize {
    text.split(|c: char| c.is_whitespace() || c == '\u{a0}').filter(|w| !w.is_empty()).count()
}

/// Whole minutes to read, at least 1.
pub fn read_minutes(text: &str) -> usize {
    ((word_count(text) as f64 / WORDS_PER_MINUTE as f64).round() as usize).max(1)
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "Long message · 12,345 characters · ~3 min read"
pub fn label(text: &str) -> String {
    format!("Long message · {} characters · ~{} min read", thousands(utf16_len(text)), read_minutes(text))
}

/// The composer counter near the cap: None while comfortably short, else "N left" or
/// "Limit reached", and whether it is in the last 2 % (desktop `is-near`).
pub fn char_counter(length: usize) -> Option<(String, bool, bool)> {
    if length < (MAX_TEXT_LENGTH as f64 * COUNTER_FROM).floor() as usize {
        return None;
    }
    let remaining = MAX_TEXT_LENGTH.saturating_sub(length);
    let full = remaining == 0;
    let near = remaining as f64 <= MAX_TEXT_LENGTH as f64 * 0.02;
    Some((if full { "Limit reached".into() } else { format!("{} left", thousands(remaining)) }, full, near))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_is_strictly_longer() {
        assert!(!is_long(&"a".repeat(3_000)));
        assert!(is_long(&"a".repeat(3_001)));
        // UTF-16 units, not bytes: 3 000 'é' are 6 000 bytes but not long.
        assert!(!is_long(&"é".repeat(3_000)));
    }

    #[test]
    fn preview_cuts_on_boundaries_and_never_inside_a_link_or_token() {
        let words = "word ".repeat(400); // 2 000 chars
        let (p, hidden) = collapsed_preview(&words);
        assert!(p.len() <= 700 && p.len() >= 420 && p.ends_with("word"));
        assert_eq!(hidden, 2_000 - p.len());
        // A line break near the target wins.
        let lines = format!("{}\n{}", "a ".repeat(300), "b ".repeat(600));
        assert_eq!(collapsed_preview(&lines).0, "a ".repeat(300).trim_end());
        // A link straddling the target is left whole or out entirely.
        let link = format!("{}https://example.com/{} tail {}", "x ".repeat(340), "p".repeat(40), "y ".repeat(400));
        let (p, _) = collapsed_preview(&link);
        assert!(!p.contains("https://") || p.contains(&format!("https://example.com/{}", "p".repeat(40))));
        let token = format!("{}<@u:abc:Somebody> {}", "z".repeat(695), "q ".repeat(400));
        let (p, _) = collapsed_preview(&token);
        assert!(!p.contains("<@u:") || p.contains("<@u:abc:Somebody>"));
    }

    #[test]
    fn labels_and_counter_match_desktop() {
        assert_eq!(label(&"word ".repeat(2_469)), "Long message · 12,345 characters · ~12 min read");
        assert_eq!(char_counter(89_999), None);
        assert_eq!(char_counter(90_000), Some(("10,000 left".into(), false, false)));
        assert_eq!(char_counter(98_000), Some(("2,000 left".into(), false, true)));
        assert_eq!(char_counter(100_000), Some(("Limit reached".into(), true, true)));
    }
}
