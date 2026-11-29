//! Display text rules shared by both apps (desktop `utils/mentionTokens.ts`,
//! `utils/messagePreviewText.ts`, Dashboard's conversation-list preview).

/// Desktop `mentionsToDisplayText`: `<@u:ID:Shinobi>` → `@Shinobi`, `<@r:ID:Mods>` → `@Mods`,
/// `<:party:ID>` → `:party:`; `@everyone` / `@here` unchanged. Wire tokens never reach a user.
pub fn mentions_to_display(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut closer = Closer::new(text);
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some((replacement, used)) = closer.close_of(tail).and_then(|end| token(tail, end)) {
            out.push_str(&replacement);
            rest = &tail[used..];
        } else {
            out.push('<');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Desktop `stripBidiControls` (utils/fileSafety.ts): bidi overrides, invisible marks and control
/// characters out of a sender-chosen label, so it cannot reorder the line. Not ZWJ / ZWNJ.
pub fn strip_bidi(s: &str) -> String {
    // The shared core set (audit I-14); ZWJ / ZWNJ stay so an emoji sequence in a label survives.
    crate::invisible::strip_labels(s)
}

/// Finds the `>` that closes a token starting at a given point, looking no further than the longest legal token (64-char id +
/// 128-char label at 4 bytes each, plus punctuation, is under 1 KiB) and remembering where the next `>` is, so a wall of `<` with no
/// `>` after it costs ONE scan instead of one per `<` (a message of 400 000 `<` took 10 s per render; security-1 F-08).
struct Closer<'a> { text: &'a str, next: Option<usize>, none_left: bool }

impl<'a> Closer<'a> {
    const MAX_TOKEN_BYTES: usize = 1024;
    fn new(text: &'a str) -> Self { Self { text, next: None, none_left: false } }
    /// The offset of the closing `>` relative to `rest` (a suffix of the text), if it is within the legal window.
    fn close_of(&mut self, rest: &str) -> Option<usize> {
        let from = self.text.len() - rest.len();
        if self.none_left { return None; }
        let abs = match self.next {
            Some(g) if g >= from => g,
            _ => match self.text[from..].find('>') {
                Some(i) => { self.next = Some(from + i); from + i }
                None => { self.none_left = true; return None; }
            },
        };
        (abs - from < Self::MAX_TOKEN_BYTES).then_some(abs - from)
    }
}

/// One token at the start of `s` (`<@u:id:label>`, `<@r:id:label>`, `<:name:id>`) → display text + bytes used.
fn token(s: &str, end: usize) -> Option<(String, usize)> {
    let body = &s[1..end];
    let ok_id = |x: &str| !x.is_empty() && x.chars().count() <= 64 && !x.contains(':');
    let ok_label = |x: &str| !x.is_empty() && x.chars().count() <= 128;
    if let Some(r) = body.strip_prefix("@u:").or_else(|| body.strip_prefix("@r:")) {
        let (id, label) = r.split_once(':')?;
        return (ok_id(id) && ok_label(label)).then(|| (format!("@{}", strip_bidi(label)), end + 1));
    }
    if let Some(r) = body.strip_prefix(':') {
        let (name, id) = r.split_once(':')?;
        return (ok_id(name) && ok_label(id)).then(|| (format!(":{}:", strip_bidi(name)), end + 1));
    }
    None
}

/// A run of message text for display: plain text, or a mention / emoji token shown as a pill.
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    Text(String),
    /// `<@u:id:label>` (`me`: it names the viewer) — or `@everyone` / `@here` (no id).
    UserMention { id: Option<String>, label: String, me: bool },
    RoleMention { id: String, label: String },
    /// `<:name:id>` — a custom emoji (drawn as `:name:` until custom emoji land).
    Emoji { name: String, id: String },
}

/// Desktop ChatPane's text renderer: split a message into text and pills.
pub fn segments(text: &str, me: Option<&str>) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Segment>| {
        if !buf.is_empty() {
            out.push(Segment::Text(std::mem::take(buf)));
        }
    };
    let mut rest = text;
    let mut closer = Closer::new(text);
    while !rest.is_empty() {
        if rest.starts_with('<') {
            if let Some(end) = closer.close_of(rest) {
                if token(rest, end).is_some() {
                    let body = &rest[1..end];
                    flush(&mut buf, &mut out);
                    if let Some(r) = body.strip_prefix("@u:") {
                        let (id, label) = r.split_once(':').unwrap();
                        out.push(Segment::UserMention { id: Some(id.into()), label: strip_bidi(label), me: me == Some(id) });
                    } else if let Some(r) = body.strip_prefix("@r:") {
                        let (id, label) = r.split_once(':').unwrap();
                        out.push(Segment::RoleMention { id: id.into(), label: strip_bidi(label) });
                    } else if let Some(r) = body.strip_prefix(':') {
                        let (name, id) = r.split_once(':').unwrap();
                        out.push(Segment::Emoji { name: strip_bidi(name), id: id.into() });
                    }
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        if let Some(word) = ["@everyone", "@here"].into_iter().find(|w| rest.starts_with(*w)) {
            flush(&mut buf, &mut out);
            out.push(Segment::UserMention { id: None, label: word[1..].into(), me: true });
            rest = &rest[word.len()..];
            continue;
        }
        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    flush(&mut buf, &mut out);
    out
}

/// Desktop's `mentionsMe` (the row highlight): @everyone / @here, or a token naming the viewer.
pub fn mentions_me(text: &str, me: &str) -> bool {
    text.contains("@everyone") || text.contains("@here") || text.contains(&format!("<@u:{me}:"))
}

/// The composer's @-pick: `@Name` on screen → `<@u:id:Name>` on the wire, for each picked
/// person still present in the text (longest names first, so `@Al` never eats `@Alice`).
pub fn encode_mentions(text: &str, picked: &[(String, String)]) -> String {
    let kinds: Vec<(char, String, String)> = picked.iter().map(|(i, n)| ('u', i.clone(), n.clone())).collect();
    encode_mentions_kinds(text, &kinds)
}

/// As [`encode_mentions`], for people (`u`) and roles (`r`): `@Mods` → `<@r:id:Mods>`.
pub fn encode_mentions_kinds(text: &str, picked: &[(char, String, String)]) -> String {
    let mut picks: Vec<&(char, String, String)> = picked.iter().collect();
    picks.sort_by_key(|(_, _, name)| std::cmp::Reverse(name.chars().count()));
    let mut out = text.to_owned();
    for (kind, id, name) in picks {
        let shown = format!("@{name}");
        let wire = format!("<@{kind}:{id}:{name}>");
        let mut result = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(&shown) {
            let after = &rest[i + shown.len()..];
            // Whole name only: "@Al" in "@Alice" is not a mention of Al.
            let whole = after.chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            result.push_str(&rest[..i]);
            result.push_str(if whole { &wire } else { &shown });
            rest = after;
        }
        result.push_str(rest);
        out = result;
    }
    out
}

/// Desktop `PREVIEW_SCAN_MAX`: previews never scan more than this many UTF-16 units.
const PREVIEW_SCAN_MAX: usize = 2000;

/// A message as ONE plain line for a list row or a notification: desktop `stripFormatting`
/// (format::plain — the real parser, so a spoiler reads "[spoiler]" and never its text), line
/// breaks become spaces. Takes the RAW text (tokens untouched); callers show tokens afterwards.
pub fn preview_plain(text: &str) -> String {
    // App themes: a ~350-character theme link reads "Theme: Ocean" (desktop toPlainText → labelThemeLinks).
    let plain = crate::app_theme::link::label_links(&crate::format::plain::strip_formatting(&crate::format::plain::clip_for_preview(text, PREVIEW_SCAN_MAX)));
    plain.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The conversation list's second line for a last message (Dashboard pane 2), `You: ` on your own.
pub fn conversation_preview(kind: &str, body_text: Option<&str>, mine: bool) -> String {
    let you = if mine { "You: " } else { "" };
    let what = match kind {
        "text" => {
            return format!("{you}{}", mentions_to_display(&preview_plain(body_text.unwrap_or(""))));
        }
        "attachment" => "Sent an attachment",
        "call_key" => "Started a call",
        "call_end" => "Call ended",
        "safety_number" => "Shared a safety code",
        "klipy_gif" => "Sent a GIF",
        "pro_gift" => "Sent a gift",
        _ => "Sent a message",
    };
    format!("{you}{what}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_are_plain_text() {
        assert_eq!(preview_plain("```rust\nfn main() {\n}\n```"), "fn main() { }");
        assert_eq!(preview_plain("**bold** and *it* and ~~no~~ and `code` and ||spoiler||"), "bold and it and no and code and [spoiler]");
        assert_eq!(preview_plain("# Title\n> quoted\n- item"), "Title quoted • item");
        assert_eq!(preview_plain("see [the doc](https://x.y/z) now"), "see the doc now");
        assert_eq!(preview_plain("snake_case_name and 2 * 3 = 6 * 1"), "snake_case_name and 2 * 3 = 6 * 1");
        assert_eq!(preview_plain("```one line```"), "one line");
        assert_eq!(conversation_preview("text", Some("```js\nlet a = 1\n```"), true), "You: let a = 1");
    }

    #[test]
    fn labels_lose_bidi_and_control_characters() {
        assert_eq!(strip_bidi("a\u{202e}b\u{200b}c\u{0}d\u{200d}e"), "abcd\u{200d}e");
        assert_eq!(mentions_to_display("<@u:1:Ev\u{202e}il> <:pa\u{200f}rty:77>"), "@Evil :party:");
        match &segments("<@u:1:Al\u{2066}> <@r:2:Mo\u{202a}ds> <:x\u{feff}y:3>", None)[..] {
            [Segment::UserMention { label: a, .. }, _, Segment::RoleMention { label: b, .. }, _, Segment::Emoji { name: c, id }] => {
                assert_eq!((a.as_str(), b.as_str(), c.as_str(), id.as_str()), ("Al", "Mods", "xy", "3"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn tokens_become_display_text() {
        assert_eq!(mentions_to_display("hi <@u:123:Shinobi> and <@r:9:Mods> <:party:77> @everyone"), "hi @Shinobi and @Mods :party: @everyone");
        assert_eq!(mentions_to_display("a < b > c <@x:1:y> <@u:1>"), "a < b > c <@x:1:y> <@u:1>");
        assert_eq!(mentions_to_display("ünï <@u:1:Zoë>"), "ünï @Zoë");
    }

    #[test]
    fn segments_and_mentions() {
        use super::Segment::*;
        assert_eq!(segments("hi <@u:7:Al> and <@u:9:Me>!", Some("9")), vec![
            Text("hi ".into()),
            UserMention { id: Some("7".into()), label: "Al".into(), me: false },
            Text(" and ".into()),
            UserMention { id: Some("9".into()), label: "Me".into(), me: true },
            Text("!".into()),
        ]);
        assert_eq!(segments("a < b <@x:1:y> @everyone", None), vec![
            Text("a < b <@x:1:y> ".into()),
            UserMention { id: None, label: "everyone".into(), me: true },
        ]);
        assert!(mentions_me("yo <@u:9:Me>", "9"));
        assert!(!mentions_me("yo <@u:91:Me>", "9"));
        assert!(mentions_me("@here look", "9"));
        assert_eq!(encode_mentions_kinds("hi @Mods and @Al", &[('r', "9".into(), "Mods".into()), ('u', "1".into(), "Al".into())]), "hi <@r:9:Mods> and <@u:1:Al>");
        assert_eq!(encode_mentions("@Al and @Alice, @Alx", &[("1".into(), "Al".into()), ("2".into(), "Alice".into())]),
            "<@u:1:Al> and <@u:2:Alice>, @Alx");
    }

    #[test]
    fn previews_match_desktop() {
        assert_eq!(conversation_preview("text", Some("hey <@u:1:Al>\nthere"), true), "You: hey @Al there");
        assert_eq!(conversation_preview("attachment", None, false), "Sent an attachment");
        assert_eq!(conversation_preview("klipy_gif", None, true), "You: Sent a GIF");
        assert_eq!(conversation_preview("poll", None, false), "Sent a message");
    }
}

/// Desktop `EMOJI_RE` (utils/emojiText.ts), verbatim: a flag pair, a keycap, or a pictographic
/// sequence with its presentation selector, skin tone, ZWJ joins and tag characters.
fn emoji_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"(?:\p{Regional_Indicator}{2}|[0-9#*]\x{FE0F}?\x{20E3}|\p{Extended_Pictographic}(?:\x{FE0F}|\x{20E3})?\p{Emoji_Modifier}?(?:\x{200D}\p{Extended_Pictographic}(?:\x{FE0F}|\x{20E3})?\p{Emoji_Modifier}?)*[\x{E0020}-\x{E007F}]*)",
        )
        .expect("EMOJI_RE")
    })
}

/// Byte ranges of the native emoji in `text` (desktop draws each at 1.25em inside text).
pub fn emoji_spans(text: &str) -> Vec<(usize, usize)> {
    emoji_re().find_iter(text).map(|m| (m.start(), m.end())).collect()
}

/// Web links in a message, exactly desktop's `URL_REGEX` (ChatPane.tsx):
/// `/https?:\/\/[^\s<>"{}|\\^`[\]]+/g` — case-sensitive, no word-start rule, and nothing is
/// trimmed (a trailing `.` stays in the link, as it does on desktop). Returns (start, end) byte
/// ranges and the URL.
pub fn find_urls(text: &str) -> Vec<(usize, usize, String)> {
    // JS `\s`: Unicode whitespace plus U+FEFF, minus U+0085.
    let stops = |c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}' || matches!(c, '<' | '>' | '"' | '{' | '}' | '|' | '\\' | '^' | '`' | '[' | ']');
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = text[i..].find("http") {
        let start = i + off;
        let after = &text[start + 4..];
        let scheme = if after.starts_with("://") { 7 } else if after.starts_with("s://") { 8 } else { i = start + 4; continue };
        let base = start + scheme;
        let len: usize = text[base..].chars().take_while(|c| !stops(*c)).map(char::len_utf8).sum();
        if len == 0 { i = start + 4; continue; }
        let end = base + len;
        out.push((start, end, text[start..end].to_owned()));
        i = end;
    }
    out
}

#[cfg(test)]
mod url_tests {
    use super::find_urls;

    fn urls(t: &str) -> Vec<String> {
        find_urls(t).into_iter().map(|u| u.2).collect()
    }

    #[test]
    fn matches_desktop_url_regex_exactly() {
        // Desktop keeps trailing punctuation and brackets in the link; only its stop set ends one.
        assert_eq!(urls("see https://cipherline.chat."), vec!["https://cipherline.chat."]);
        assert_eq!(urls("(http://a.b/c_(d)) and https://x.y/z?q=1!"), vec!["http://a.b/c_(d))", "https://x.y/z?q=1!"]);
        // Case-sensitive scheme, any other scheme or an empty body is not a link.
        assert!(urls("javascript:alert(1) ftp://x HTTPS://X.y http://").is_empty());
        // No word-start rule: it links inside a word, like the regex.
        assert_eq!(urls("xhttp://no"), vec!["http://no"]);
        assert_eq!(urls("two: https://a.io https://b.io/é"), vec!["https://a.io", "https://b.io/é"]);
        // The stop set: whitespace < > " { } | \\ ^ ` [ ].
        assert_eq!(urls("<https://a.b/c>"), vec!["https://a.b/c"]);
        assert_eq!(urls("https://a.b/{x}"), vec!["https://a.b/"]);
        assert_eq!(urls("https://a.b/p|q^r`s[t]u\\v\"w"), vec!["https://a.b/p"]);
        // `https://x` ends at a stop char and the next scheme starts a new match.
        assert_eq!(urls("https://a.bhttps://c.d"), vec!["https://a.bhttps://c.d"]);
        let t = "é https://x.io z";
        let (s, e, u) = find_urls(t).remove(0);
        assert_eq!((&t[s..e], u.as_str()), ("https://x.io", "https://x.io"));
    }
}

#[cfg(test)]
mod emoji_span_tests {
    use super::emoji_spans;

    #[test]
    fn matches_desktop_emoji_re() {
        let spans = |t: &str| emoji_spans(t).into_iter().map(|(s, e)| t[s..e].to_owned()).collect::<Vec<_>>();
        assert_eq!(spans("hi 😀 there"), vec!["😀"]);
        assert_eq!(spans("👍🏽 ok"), vec!["👍🏽"]);
        assert_eq!(spans("🇺🇸 flag"), vec!["🇺🇸"]);
        assert_eq!(spans("family 👨\u{200D}👩\u{200D}👧"), vec!["👨\u{200D}👩\u{200D}👧"]);
        assert_eq!(spans("key 1\u{FE0F}\u{20E3}"), vec!["1\u{FE0F}\u{20E3}"]);
        assert_eq!(spans("❤\u{FE0F} love"), vec!["❤\u{FE0F}"]);
        // Digits, letters and plain punctuation are never emoji.
        assert!(spans("abc 123 #tag *x").is_empty());
    }
}

/// Desktop `isEmojiOnly` (utils/emojiText.ts): only emoji — native and/or custom `<:name:id>`
/// tokens — and whitespace. A mention token or any other text makes it false.
pub fn is_emoji_only(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() { return false; }
    segments(t, None).into_iter().all(|seg| match seg {
        Segment::Emoji { .. } => true,
        Segment::Text(s) => {
            let mut rest = String::new();
            let mut at = 0;
            for (a, b) in emoji_spans(&s) { rest.push_str(&s[at..a]); at = b; }
            rest.push_str(&s[at..]);
            rest.trim().is_empty()
        }
        _ => false,
    })
}

/// Desktop `countEmojis`: native emoji AND custom tokens, each one "emoji".
pub fn count_emojis(text: &str) -> usize {
    segments(text, None).into_iter().map(|seg| match seg {
        Segment::Emoji { .. } => 1,
        Segment::Text(s) => emoji_spans(&s).len(),
        _ => 0,
    }).sum()
}

/// Desktop's jumbo tiers for an emoji-only message (ChatPane `fontSize`): 1–3 → 3×, 4–5 → 2×,
/// 6–8 → 1.5×, otherwise (or not emoji-only) 1×. The caller skips long messages.
pub fn jumbo_scale(text: &str) -> f32 {
    if !is_emoji_only(text) { return 1.0; }
    match count_emojis(text) { 0..=3 => 3.0, 4..=5 => 2.0, 6..=8 => 1.5, _ => 1.0 }
}

#[cfg(test)]
mod jumbo_tests {
    use super::*;

    #[test]
    fn emoji_only_and_counts_match_desktop() {
        for (t, n) in [("😂", 1), ("👍🏽", 1), ("❤\u{FE0F}", 1), ("🇺🇸", 1), ("1\u{FE0F}\u{20E3}", 1), ("#\u{20E3}", 1),
            ("👨\u{200D}👩\u{200D}👧", 1), ("👍🏽👍🏽👍🏽", 3), ("🇺🇸🇬🇧", 2), ("👩🏽\u{200D}💻", 1), ("😂 🇺🇸 1\u{FE0F}\u{20E3}", 3)] {
            assert!(is_emoji_only(t), "{t}");
            assert_eq!(count_emojis(t), n, "{t}");
        }
        for t in ["hi 👍", "12", "#1", "US", "👍 ok", "", "   ", "<@u:1:Al> 😂", "@everyone"] {
            assert!(!is_emoji_only(t), "{t:?}");
        }
    }

    #[test]
    fn custom_tokens_count_like_glyphs_and_mix_with_native() {
        assert!(is_emoji_only("<:partyblob:e1> 🎉"));
        assert_eq!(count_emojis("<:partyblob:e1> 🎉"), 2);
        assert!(is_emoji_only("<:a:p_0123456789abcdef0123456789abcdef>"));
        assert!(!is_emoji_only("<:a:e1> hi"));
        // The tiers: <=3 -> 3x, <=5 -> 2x, <=8 -> 1.5x, more -> 1x.
        assert_eq!(jumbo_scale("<:a:e1> 😂"), 3.0);
        assert_eq!(jumbo_scale("😂😂😂😂"), 2.0);
        assert_eq!(jumbo_scale("<:a:e1><:a:e1><:a:e1><:a:e1><:a:e1>"), 2.0);
        assert_eq!(jumbo_scale("😂😂😂😂😂😂"), 1.5);
        assert_eq!(jumbo_scale("😂😂😂😂😂😂😂😂😂"), 1.0);
        assert_eq!(jumbo_scale("hello 😂"), 1.0);
        assert_eq!(jumbo_scale(""), 1.0);
    }

    /// security-1 F-08: a wall of "<" is linear, and a legal longest token still parses.
    #[test]
    fn a_wall_of_open_brackets_is_linear_and_long_legal_tokens_survive() {
        let t = std::time::Instant::now();
        let wall = "<".repeat(300_000);
        assert_eq!(mentions_to_display(&wall), wall);
        assert_eq!(segments(&wall, None).len(), 1);
        assert!(t.elapsed().as_secs() < 5, "took {:?}", t.elapsed());
        let id = "i".repeat(64);
        let label = "\u{1F600}".repeat(128);
        let tok = format!("<@u:{id}:{label}>");
        assert_eq!(mentions_to_display(&tok), format!("@{label}"));
    }
}
