//! Desktop `utils/formatting/plainText.ts` + `utils/messagePreviewText.ts` `toPlainText`: message
//! text reduced to what it SAYS, for every surface outside the bubble (conversation list, reply
//! quotes, "Replying to", notifications, pins, search). A spoiler NEVER previews its content.

use super::markdown::{parse_message, Block, Inline, LinkKind, ListBlock};

pub const SPOILER_PLACEHOLDER: &str = "[spoiler]";
/// Desktop `PREVIEW_SCAN_MAX`, in UTF-16 units.
pub const PREVIEW_SCAN_MAX: usize = 2000;

fn inline_plain(nodes: &[Inline], out: &mut String) {
    for n in nodes {
        match n {
            Inline::Text(v) | Inline::Code(v) => out.push_str(v),
            Inline::CodeBlock { v, .. } => { out.push('\n'); out.push_str(v); out.push('\n'); }
            Inline::Spoiler(_) => out.push_str(SPOILER_PLACEHOLDER),
            Inline::Link { c, .. } | Inline::Strong(c) | Inline::Em(c) | Inline::U(c) | Inline::Strike(c) | Inline::Size { c, .. } => inline_plain(c, out),
        }
    }
}

fn s_plain(nodes: &[Inline]) -> String { let mut s = String::new(); inline_plain(nodes, &mut s); s }

fn list_plain(list: &ListBlock, indent: &str, out: &mut Vec<String>) {
    for (i, item) in list.items.iter().enumerate() {
        let marker = if list.ordered { format!("{}. ", list.start + i as u64) } else { "• ".to_owned() };
        out.push(format!("{indent}{marker}{}", s_plain(&item.c)));
        if let Some(sub) = &item.sub { list_plain(sub, &format!("{indent}  "), out); }
    }
}

fn blocks_plain(blocks: &[Block], out: &mut Vec<String>) {
    for b in blocks {
        match b {
            Block::Para { c, .. } => out.push(s_plain(c).trim_matches('\n').to_owned()),
            Block::Heading { c, .. } | Block::Subtext { c } => out.push(s_plain(c)),
            Block::Quote { c } => blocks_plain(c, out),
            Block::List(l) => list_plain(l, "", out),
        }
    }
}

/// Message text with the formatting syntax removed (spoilers hidden).
pub fn strip_formatting(text: &str) -> String {
    if text.is_empty() { return String::new(); }
    let mut out = Vec::new();
    blocks_plain(&parse_message(text), &mut out);
    out.join("\n")
}

/// `text` cut to `max` UTF-16 units, never between the halves of a surrogate pair.
pub fn clip_for_preview(text: &str, max: usize) -> String {
    let u: Vec<u16> = text.encode_utf16().collect();
    if u.len() <= max { return text.to_owned(); }
    let mut cut = max;
    if (0xd800..=0xdbff).contains(&u[cut - 1]) { cut -= 1; }
    String::from_utf16_lossy(&u[..cut])
}

/// Desktop `toPlainText`: cut, formatting removed, tokens shown as display text.
pub fn to_plain_text(text: &str) -> String {
    // Desktop toPlainText: a theme link (~350 characters of code) reads as "Theme: Ocean" (app_theme::link).
    crate::text::mentions_to_display(&crate::app_theme::link::label_links(&strip_formatting(&clip_for_preview(text, PREVIEW_SCAN_MAX))))
}

/// `toPlainText(text, { tokens: 'keep' })`: tokens left for a caller that draws them itself.
pub fn to_plain_text_keep_tokens(text: &str) -> String {
    crate::app_theme::link::label_links(&strip_formatting(&clip_for_preview(text, PREVIEW_SCAN_MAX)))
}

fn is_url_unit(c: char) -> bool {
    !(c.is_whitespace_js() || "<>\"{}|\\^`[]".contains(c))
}

trait JsSpace { fn is_whitespace_js(self) -> bool; }
impl JsSpace for char {
    fn is_whitespace_js(self) -> bool {
        let u = self as u32;
        u <= 0xffff && super::markdown::js_space(u as u16)
    }
}

/// `https?://[^\s<>"{}|\\^`[\]]+`, globally, in a text node.
fn urls_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    let b = text.as_bytes();
    while i < b.len() {
        let rest = &text[i..];
        let start = if rest.starts_with("https://") { Some(8) } else if rest.starts_with("http://") { Some(7) } else { None };
        if let Some(p) = start {
            let body = &rest[p..];
            let len: usize = body.chars().take_while(|&c| is_url_unit(c)).map(char::len_utf8).sum();
            if len > 0 {
                out.push(rest[..p + len].to_owned());
                i += p + len;
                continue;
            }
        }
        i += rest.chars().next().map(char::len_utf8).unwrap_or(1);
    }
    out
}

/// A URL without the sentence punctuation after it.
fn trim_url(u: &str) -> String {
    let mut end = u.len();
    // Running counts of the prefix `u[..end]`, kept in step as characters are trimmed: counting the whole prefix per trailing
    // ")" made `https://a` + 100 000 x ")" quadratic (a 65 s stall of the message list; security-1 F-03).
    let opens = u.bytes().filter(|&b| b == b'(').count();
    let mut closes = u.bytes().filter(|&b| b == b')').count();
    loop {
        let Some(c) = u[..end].chars().last() else { return String::new() };
        if ".,:;!?'\"*_~".contains(c) { end -= c.len_utf8(); continue; }
        if c == ')' {
            if opens < closes { end -= 1; closes -= 1; continue; }
        }
        return u[..end].to_owned();
    }
}

fn collect_inline(nodes: &[Inline], out: &mut Vec<String>, angle: bool) {
    for n in nodes {
        match n {
            Inline::Text(v) => for m in urls_in(v) { out.push(trim_url(&m)); },
            Inline::Link { url, kind, .. } => if *kind == LinkKind::Masked || angle { out.push(url.clone()); },
            Inline::Code(_) | Inline::CodeBlock { .. } | Inline::Spoiler(_) => {}
            Inline::Strong(c) | Inline::Em(c) | Inline::U(c) | Inline::Strike(c) | Inline::Size { c, .. } => collect_inline(c, out, angle),
        }
    }
}

fn collect_list(l: &ListBlock, out: &mut Vec<String>, angle: bool) {
    for it in &l.items { collect_inline(&it.c, out, angle); if let Some(s) = &it.sub { collect_list(s, out, angle); } }
}

fn collect_blocks(blocks: &[Block], out: &mut Vec<String>, angle: bool) {
    for b in blocks {
        match b {
            Block::Quote { c } => collect_blocks(c, out, angle),
            Block::List(l) => collect_list(l, out, angle),
            Block::Para { c, .. } | Block::Heading { c, .. } | Block::Subtext { c } => collect_inline(c, out, angle),
        }
    }
}

fn dedupe(v: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// Every link a message shares (bare, masked destinations, `<url>`), not inside code or a spoiler.
pub fn shared_links_of(text: &str) -> Vec<String> {
    if text.is_empty() { return Vec::new(); }
    let mut out = Vec::new();
    collect_blocks(&parse_message(text), &mut out, true);
    dedupe(out)
}

/// The URLs a message shows embeds for: bare URLs and masked destinations; not code, spoilers,
/// labels, or `<url>` (the sender opted out).
pub fn embed_urls_of(text: &str) -> Vec<String> {
    if text.is_empty() { return Vec::new(); }
    let mut out = Vec::new();
    collect_blocks(&parse_message(text), &mut out, false);
    dedupe(out)
}

/// A one-line surface's excerpt (pins, search results): the plain text, at most 400 characters
/// (desktop `previewSnippet(toPlainText(text))`).
pub fn snippet(text: &str) -> String {
    to_plain_text(text).chars().take(400).collect()
}

/// Desktop `messageTextMatches`: the query (already trimmed + lower-cased) against the text as
/// displayed — formatting removed, spoilers hidden, tokens as `@name`.
pub fn matches_query(text: &str, q: &str) -> bool {
    q.is_empty() || crate::text::mentions_to_display(&strip_formatting(text)).to_lowercase().contains(q)
}
