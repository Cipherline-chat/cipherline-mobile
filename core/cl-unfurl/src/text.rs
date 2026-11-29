//! Plain display text. Everything that reaches a preview from a page or an API passes through here: no markup is ever
//! rendered, control and bidi-override characters are removed, whitespace is collapsed and the length is bounded.

/// Desktop `cleanText` (media-embed/youtube-oembed.ts).
pub fn clean_text(v: &str, max: usize) -> String {
    let mut out = String::with_capacity(v.len().min(max * 4 + 8));
    for ch in v.chars() {
        let c = ch as u32;
        if c < 0x20 || c == 0x7f || (0x80..0xa0).contains(&c) { out.push(' '); continue; }
        if (0x202a..=0x202e).contains(&c) || (0x2066..=0x2069).contains(&c) || c == 0x200e || c == 0x200f { continue; }
        out.push(ch);
    }
    let collapsed = collapse_ws(&out);
    truncate_ellipsis(&collapsed, max, false)
}

/// Desktop `cleanEmbedText` (packages/shared/link-embeds.ts): also drops U+061C and the BOM, and never walks an absurd string.
pub fn clean_embed_text(v: &str, max: usize) -> Option<String> {
    let mut out = String::new();
    for (n, ch) in v.chars().enumerate() {
        if n + 1 > max * 4 + 64 { break; }
        let c = ch as u32;
        if c < 0x20 || c == 0x7f || (0x80..0xa0).contains(&c) { out.push(' '); continue; }
        if (0x202a..=0x202e).contains(&c) || (0x2066..=0x2069).contains(&c) || c == 0x200e || c == 0x200f || c == 0x061c || c == 0xfeff { continue; }
        out.push(ch);
    }
    let out = collapse_ws(&out);
    if out.is_empty() { return None; }
    Some(truncate_ellipsis(&out, max, true))
}

/// JS `\s+` → one space, then trim.
pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending = false;
    for ch in s.chars() {
        if ch.is_whitespace() || ch == '\u{feff}' { pending = !out.is_empty(); continue; }
        if pending { out.push(' '); pending = false; }
        out.push(ch);
    }
    out
}

fn truncate_ellipsis(s: &str, max: usize, trim_end: bool) -> String {
    let n = s.chars().count();
    if n <= max { return s.to_owned(); }
    let head: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", if trim_end { head.trim_end() } else { head.as_str() })
}

/// An https URL without credentials or an explicit port, bounded; its href. (shared `safeEmbedHttpsUrl`.)
pub fn safe_https_url(v: &str) -> Option<String> {
    if v.is_empty() || v.len() > 2048 { return None; }
    let u = url::Url::parse(v).ok()?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() || u.host_str().is_none() { return None; }
    (u.as_str().len() <= 2048).then(|| u.to_string())
}

/// `#rgb` / `#rrggbb` (any case) → lower-case `#rrggbb`.
pub fn normalize_color(v: &str) -> Option<String> {
    let s = v.trim().to_ascii_lowercase();
    let hex = s.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) { return None; }
    match hex.len() {
        6 => Some(s),
        3 => { let b: Vec<char> = hex.chars().collect(); Some(format!("#{0}{0}{1}{1}{2}{2}", b[0], b[1], b[2])) }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_bidi_and_whitespace_are_cleaned_and_text_is_bounded() {
        assert_eq!(clean_text("  a\u{0000}b\u{202e}c \n\t d  ", 100), "a bc d");
        assert_eq!(clean_text(&"x".repeat(50), 10), format!("{}…", "x".repeat(9)));
        assert_eq!(clean_embed_text("\u{feff}hi\u{061c}\u{2067}!", 10).as_deref(), Some("hi!"));
        assert_eq!(clean_embed_text("   ", 10), None);
        assert_eq!(clean_embed_text("abcdefghij kl", 8).as_deref(), Some("abcdefg…"));
    }

    #[test]
    fn colours_and_urls_are_normalised() {
        assert_eq!(normalize_color("#ABC").as_deref(), Some("#aabbcc"));
        assert_eq!(normalize_color("#A1B2C3").as_deref(), Some("#a1b2c3"));
        assert_eq!(normalize_color("red"), None);
        assert_eq!(normalize_color("#12345"), None);
        assert!(safe_https_url("https://a.example/x").is_some());
        for bad in ["http://a.example/", "https://u:p@a.example/", "https://a.example:8443/", "javascript:alert(1)", ""] {
            assert!(safe_https_url(bad).is_none(), "{bad}");
        }
    }
}
