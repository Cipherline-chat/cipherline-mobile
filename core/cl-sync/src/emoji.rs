//! Standard emoji, from the dataset desktop's picker uses (emoji-mart 15, `data/emoji.json`,
//! made by `scripts/gen-emoji.py`). Mirrors desktop `emojiSearch.ts` (the ranking),
//! `emojiNames.ts` (`toShortcode`), `nativeEmojiShortcodes.ts` (what `:name:` means) and
//! `composerShortcodeTyping` (a typed `:name:` becomes the glyph as the closing colon lands).
//! Custom emojis (My Emojis, server emojis) come with their own sync.
use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

use crate::engine::Engine;

pub struct EmojiEntry {
    pub id: String,
    pub name: String,
    pub keywords: Vec<String>,
    /// Default glyph first, then the five skin tones when the emoji has them.
    pub skins: Vec<String>,
}

struct Data {
    emojis: Vec<EmojiEntry>,
    by_id: HashMap<String, usize>,
    categories: Vec<(String, Vec<usize>)>,
    /// shortcode → index (ids beat names, then dataset order — desktop's claim order).
    by_name: HashMap<String, usize>,
}

fn data() -> &'static Data {
    static D: OnceLock<Data> = OnceLock::new();
    D.get_or_init(|| {
        let v: Value = serde_json::from_str(include_str!("../data/emoji.json")).expect("emoji.json");
        let mut emojis = Vec::new();
        let mut by_id = HashMap::new();
        // The dataset's own order (category order) is the "dataset order" desktop relies on.
        let cats: Vec<(String, Vec<String>)> = v["c"].as_array().unwrap().iter()
            .map(|c| (c[0].as_str().unwrap().to_owned(), c[1].as_array().unwrap().iter().map(|i| i.as_str().unwrap().to_owned()).collect()))
            .collect();
        let e = v["e"].as_object().unwrap();
        let mut push = |id: &str| {
            if by_id.contains_key(id) { return; }
            if let Some(x) = e.get(id) {
                by_id.insert(id.to_owned(), emojis.len());
                emojis.push(EmojiEntry {
                    id: id.to_owned(),
                    name: x[0].as_str().unwrap_or("").to_owned(),
                    keywords: x[1].as_str().unwrap_or("").split(' ').filter(|k| !k.is_empty()).map(str::to_owned).collect(),
                    skins: x[2].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                });
            }
        };
        for (_, ids) in &cats { for id in ids { push(id); } }
        let categories = cats.iter().map(|(c, ids)| (c.clone(), ids.iter().filter_map(|i| by_id.get(i).copied()).collect())).collect();
        let mut by_name = HashMap::new();
        let mut claim = |k: String, i: usize| { if !k.is_empty() { by_name.entry(k).or_insert(i); } };
        for (i, x) in emojis.iter().enumerate() { claim(x.id.to_lowercase(), i); }
        for (i, x) in emojis.iter().enumerate() { claim(to_shortcode(&x.id), i); }
        if let Some(a) = v["a"].as_object() {
            for (alias, id) in a {
                if let Some(&i) = id.as_str().and_then(|id| by_id.get(id)) { claim(alias.to_lowercase(), i); claim(to_shortcode(alias), i); }
            }
        }
        for (i, x) in emojis.iter().enumerate() { claim(to_shortcode(&x.name), i); }
        Data { emojis, by_id, categories, by_name }
    })
}

/// Desktop `toShortcode`: lowercase, punctuation dropped, spaces / dashes to underscores.
pub fn to_shortcode(raw: &str) -> String {
    let mut s = String::new();
    for c in raw.to_lowercase().chars() {
        if "'’.,!?:;()&\"*/\\".contains(c) { continue; }
        if c.is_whitespace() || c == '-' || ('\u{2010}'..='\u{2015}').contains(&c) || c == '\u{2212}' { s.push('_'); continue; }
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '+' { s.push(c); }
    }
    let mut out = String::new();
    for c in s.chars() { if !(c == '_' && out.ends_with('_')) { out.push(c); } }
    out.trim_matches('_').to_owned()
}

/// Desktop `toShortcodeQuery`: like `to_shortcode` but keeps a trailing underscore.
pub fn to_shortcode_query(raw: &str) -> String {
    let mut s = String::new();
    for c in raw.to_lowercase().chars() {
        if c.is_whitespace() || c == '-' || ('\u{2010}'..='\u{2015}').contains(&c) || c == '\u{2212}' { s.push('_'); continue; }
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '+' { s.push(c); }
    }
    let mut out = String::new();
    for c in s.chars() { if !(c == '_' && out.ends_with('_')) { out.push(c); } }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub id: String,
    pub native: String,
    pub name: String,
    pub shortcode: String,
}

fn glyph(e: &EmojiEntry, skin: usize) -> String {
    e.skins.get(skin).or(e.skins.first()).cloned().unwrap_or_default()
}

/// Desktop `searchEmoji`: nothing under 2 characters; exact id / name, then prefix, then
/// contains, then a keyword prefix, then the name contains it; ties by id.
pub fn search(query: &str, limit: usize, skin: usize) -> Vec<Suggestion> {
    if query.chars().count() < 2 { return vec![]; }
    let q = query.to_lowercase();
    let qn = to_shortcode_query(query);
    let mut scored: Vec<(u8, &EmojiEntry)> = Vec::new();
    for e in &data().emojis {
        if e.skins.is_empty() { continue; }
        let id = e.id.to_lowercase();
        let idn = to_shortcode(&id);
        let name_sc = to_shortcode(&e.name);
        let score = if id == q || idn == qn || name_sc == qn { 0 }
            else if id.starts_with(&q) || idn.starts_with(&qn) { 1 }
            else if id.contains(&q) || idn.contains(&qn) { 2 }
            else if e.keywords.iter().any(|k| k.to_lowercase().starts_with(&q)) { 3 }
            else if name_sc.contains(&qn) || e.name.to_lowercase().contains(&q) { 4 }
            else { continue };
        scored.push((score, e));
    }
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    scored.into_iter().take(limit).map(|(_, e)| Suggestion { id: e.id.clone(), native: glyph(e, skin), name: e.name.clone(), shortcode: to_shortcode(&e.name) }).collect()
}

/// The glyph a `:shortcode:` names, if any.
pub fn by_shortcode(name: &str, skin: usize) -> Option<String> {
    let d = data();
    d.by_name.get(&name.to_lowercase()).or_else(|| d.by_name.get(&to_shortcode(name))).map(|&i| glyph(&d.emojis[i], skin))
}

/// An emoji's name ("Face with Tears of Joy"), for labels.
pub fn name_of(id: &str) -> Option<String> {
    let d = data();
    d.by_id.get(id).map(|&i| d.emojis[i].name.clone())
}

pub fn by_id(id: &str, skin: usize) -> Option<String> {
    let d = data();
    d.by_id.get(id).map(|&i| glyph(&d.emojis[i], skin))
}

/// The open `:query` at the end of a draft (the autocomplete's input), or None. A shortcode must
/// not directly follow a letter or digit (`http://x` and `12:30` are not emoji).
pub fn open_query(draft: &str) -> Option<(usize, String)> {
    let colon = draft.rfind(':')?;
    let q = &draft[colon + 1..];
    if q.is_empty() || q.chars().any(|c| c.is_whitespace() || c == ':') { return None; }
    if draft[..colon].chars().next_back().is_some_and(|c| c.is_alphanumeric()) { return None; }
    Some((colon, q.to_owned()))
}

/// Live conversion: when the draft now ends with a complete `:name:` that names a standard
/// emoji (and does not follow a letter or digit), the draft with it replaced by the glyph.
pub fn convert_typed(draft: &str, skin: usize) -> Option<String> {
    let body = draft.strip_suffix(':')?;
    let open = body.rfind(':')?;
    if is_inside_code(&body[..open]) { return None; }
    let name = &body[open + 1..];
    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c == ':') { return None; }
    if body[..open].chars().next_back().is_some_and(|c| c.is_alphanumeric()) { return None; }
    let g = by_shortcode(name, skin)?;
    Some(format!("{}{}", &body[..open], g))
}

/// The send-time safety net (desktop composerEmojiShortcodes, step 4): every `:name:` naming a
/// standard emoji, not directly after a letter or digit, becomes its glyph. Text that was pasted
/// or typed too fast for the live conversion still goes out as desktop would send it.
pub fn convert_all(text: &str, skin: usize) -> String {
    if !text.contains(':') { return text.to_owned(); }
    // Code is left alone (desktop composerShortcodeTyping "skipped inside code").
    if text.contains('`') {
        return split_code(text).into_iter().map(|(code, seg)| if code { seg.to_owned() } else { convert_all_plain_or_tokens(seg, skin) }).collect();
    }
    convert_all_plain_or_tokens(text, skin)
}

/// Desktop `isInsideCode(before)`: the END of `before` sits in a ``` block (odd fence count) or,
/// outside fences, after an odd number of single backticks on its current line.
pub fn is_inside_code(before: &str) -> bool {
    let mut fence_open = false;
    let mut line_ticks = 0usize;
    let b = before.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i..].starts_with(b"```") { fence_open = !fence_open; i += 3; continue; }
        if !fence_open {
            match b[i] { b'\n' => line_ticks = 0, b'`' => line_ticks += 1, _ => {} }
        }
        i += 1;
    }
    fence_open || line_ticks % 2 == 1
}

/// (is_code, slice) runs of `text`: ``` fenced blocks and `inline` spans (per line) are code.
fn split_code(text: &str) -> Vec<(bool, &str)> {
    let mut out: Vec<(bool, &str)> = Vec::new();
    let mut start = 0;
    let mut prev_code = false;
    for (i, _) in text.char_indices() {
        // Is the character at `i` code? Inside = state after consuming up to i; the backtick
        // characters themselves belong to the code run.
        let here = is_inside_code(&text[..i]) || text[i..].starts_with('`');
        if i > 0 && here != prev_code { out.push((prev_code, &text[start..i])); start = i; }
        prev_code = here;
    }
    if start < text.len() { out.push((prev_code, &text[start..])); }
    out
}

fn convert_all_plain_or_tokens(text: &str, skin: usize) -> String {
    if !text.contains(':') { return text.to_owned(); }
    // Mention / custom-emoji tokens (`<:name:id>`, `<@u:id:Name>`) pass through untouched: the
    // `:name:` inside a personal emoji's token must never become a standard glyph.
    if text.contains("<:") || text.contains("<@") {
        let mut out = String::with_capacity(text.len());
        let mut plain_from = 0;
        let mut i = 0;
        while let Some(off) = text[i..].find('<') {
            let at = i + off;
            let rest = &text[at..];
            match rest.find('>').filter(|e| (rest.starts_with("<:") || rest.starts_with("<@")) && !rest[1..*e].contains('<')) {
                Some(end) => {
                    out.push_str(&convert_plain(&text[plain_from..at], skin));
                    out.push_str(&rest[..=end]);
                    i = at + end + 1;
                    plain_from = i;
                }
                None => i = at + 1,
            }
        }
        out.push_str(&convert_plain(&text[plain_from..], skin));
        return out;
    }
    convert_plain(text, skin)
}

fn convert_plain(text: &str, skin: usize) -> String {
    if !text.contains(':') { return text.to_owned(); }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(':') {
        let (before, after) = rest.split_at(open);
        let after = &after[1..];
        let prev = format!("{out}{before}");
        let name_len = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '+' || c == '-')).unwrap_or(after.len());
        let name = &after[..name_len];
        let closes = after[name_len..].starts_with(':');
        let glued = prev.chars().next_back().is_some_and(|c| c.is_alphanumeric());
        match (closes && !name.is_empty() && !glued).then(|| by_shortcode(name, skin)).flatten() {
            Some(g) => { out = prev + &g; rest = &after[name_len + 1..]; }
            None => { out = prev + ":"; rest = after; }
        }
    }
    out + rest
}

/// Category ids in picker order, with desktop's (emoji-mart's) labels.
pub fn category_label(id: &str) -> &'static str {
    match id {
        "frequent" => "Frequently Used",
        "people" => "Smileys & People",
        "nature" => "Animals & Nature",
        "foods" => "Food & Drink",
        "activity" => "Activity",
        "places" => "Travel & Places",
        "objects" => "Objects",
        "symbols" => "Symbols",
        "flags" => "Flags",
        _ => "Emoji",
    }
}

/// (category id, [(emoji id, glyph, name)]) for the whole picker.
pub fn categories(skin: usize) -> Vec<(String, Vec<(String, String, String)>)> {
    let d = data();
    d.categories.iter().map(|(c, ids)| (c.clone(), ids.iter().map(|&i| (d.emojis[i].id.clone(), glyph(&d.emojis[i], skin), d.emojis[i].name.clone())).collect())).collect()
}

const RECENT_KEY: &str = "emoji.recent";
const RECENT_MAX: usize = 32;

impl Engine {
    /// The picker's skin tone (0 = default yellow, 1–5 = light → dark).
    pub fn emoji_skin(&self) -> usize {
        self.setting("emoji.skin").and_then(|s| s.parse().ok()).filter(|n: &usize| *n <= 5).unwrap_or(0)
    }

    pub fn set_emoji_skin(&self, skin: usize) {
        let _ = self.set_setting("emoji.skin", Some(&skin.min(5).to_string()));
    }

    /// Frequently used: most recent first.
    pub fn recent_emojis(&self) -> Vec<String> {
        self.setting(RECENT_KEY).and_then(|j| serde_json::from_str::<Vec<String>>(&j).ok()).unwrap_or_default()
            .into_iter().filter(|id| data().by_id.contains_key(id)).collect()
    }

    pub fn record_emoji_use(&self, id: &str) {
        if !data().by_id.contains_key(id) { return; }
        let mut v = self.recent_emojis();
        v.retain(|x| x != id);
        v.insert(0, id.to_owned());
        v.truncate(RECENT_MAX);
        let _ = self.set_setting(RECENT_KEY, Some(&serde_json::to_string(&v).unwrap_or_default()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcodes_and_search_follow_desktop() {
        assert_eq!(to_shortcode("Red Heart"), "red_heart");
        assert_eq!(to_shortcode("Flag: United States"), "flag_united_states");
        assert_eq!(to_shortcode_query("red "), "red_");
        assert_eq!(by_shortcode("+1", 0).as_deref(), Some("👍"));
        assert_eq!(by_shortcode("thumbsup", 0).as_deref(), Some("👍"));
        assert_eq!(by_shortcode("red_heart", 0).as_deref(), Some("❤️"));
        assert_eq!(by_shortcode("+1", 3).as_deref(), Some("👍🏽"));
        assert!(search("h", 8, 0).is_empty());
        let s = search("heart", 8, 0);
        assert_eq!(s[0].id, "heart");
        assert!(s.len() == 8);
        assert_eq!(search("joy", 1, 0)[0].native, "😂");
    }

    #[test]
    fn typed_shortcodes_convert_only_as_whole_words() {
        assert_eq!(convert_typed("love it :heart:", 0).as_deref(), Some("love it ❤️"));
        assert_eq!(convert_typed(":fire:", 0).as_deref(), Some("🔥"));
        assert_eq!(convert_typed("12:30:", 0), None);
        assert_eq!(convert_typed("nope :notanemoji:", 0), None);
        assert_eq!(convert_typed("a:fire:", 0), None);
        assert_eq!(open_query("hi :hea"), Some((3, "hea".into())));
        assert_eq!(open_query("http://x"), None);
        assert_eq!(open_query("hi :"), None);
        assert_eq!(categories(0).len(), 8);
        assert_eq!(convert_all("love it :heart: and :fire::fire: at 12:30:00 <@u:abc:fire> a:fire:", 0), "love it ❤️ and 🔥🔥 at 12:30:00 <@u:abc:fire> a:fire:");
    }
}

#[cfg(test)]
mod code_tests {
    use super::*;

    #[test]
    fn inside_code_matches_desktop() {
        assert!(is_inside_code("a `b"));
        assert!(!is_inside_code("a `b` c"));
        assert!(is_inside_code("x ```\nfoo"));
        assert!(!is_inside_code("x ```\nfoo\n``` y"));
        assert!(!is_inside_code("`a\nb")); // a single tick does not span lines
        // Multi-byte text before the check must not split a character (this once panicked).
        assert!(!is_inside_code("😂 héllo "));
        assert!(is_inside_code("😂 `é"));
        assert_eq!(convert_all("😂 `é` :smile: ❤️", 0).contains(":smile:"), false);
    }

    #[test]
    fn code_is_not_converted() {
        let plain = convert_all("hi :smile:", 0);
        assert_ne!(plain, "hi :smile:");
        assert_eq!(convert_all("run `:smile:` now", 0), "run `:smile:` now");
        assert_eq!(convert_all("```\n:smile:\n```", 0), "```\n:smile:\n```");
        let mixed = convert_all("`:smile:` :smile:", 0);
        assert!(mixed.starts_with("`:smile:` ") && !mixed.ends_with(":smile:"));
        assert!(convert_typed("see `:smile:", 0).is_none());
        assert!(convert_typed("see :smile:", 0).is_some());
    }
}
