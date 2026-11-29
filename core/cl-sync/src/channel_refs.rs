//! `#channel` links in server-channel messages — a port of desktop `utils/channelRefs.ts`
//! (and `ChannelRefPill.tsx`'s view rules). Wire format (`packages/shared/content.ts`
//! `ChannelRef`): the text carries the plain `#name`; an optional `channel_refs: [{id, name}]`
//! array on the text / edit content says which channel each `#name` names. A reader resolves a
//! ref BY ID against the channels it can view; anything else is the neutral `#unknown-channel`.
//!
//! Offsets here are BYTE offsets into the UTF-8 text (desktop uses UTF-16 indices; every
//! boundary character involved is ASCII or compared by char, so the results agree).
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::servers::Channel;
use crate::text::Segment;

/// The one label every unresolvable ref renders as (private, deleted, other server).
pub const UNAVAILABLE_CHANNEL_LABEL: &str = "unknown-channel";
pub const MAX_CHANNEL_REFS: usize = 25;
const MAX_REF_NAME_LEN: usize = 100;
const MAX_REF_ID_LEN: usize = 64;
const MAX_QUERY_LEN: usize = 50;
pub const MAX_CHANNEL_REF_SPANS: usize = 500;

const VIEW_CHANNEL: u64 = 1 << 16;
const ADMINISTRATOR: u64 = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelRef {
    pub id: String,
    pub name: String,
}

// ── composer trigger ────────────────────────────────────────────────────────────────

/// Desktop `isInsideCode`: the END of `before` sits inside a ``` block or an unclosed `code` span.
pub fn is_inside_code(before: &str) -> bool {
    let fences = before.matches("```").count();
    if fences % 2 == 1 {
        return true;
    }
    // Remove fenced blocks, then count single backticks on the current line.
    let mut no_fences = String::with_capacity(before.len());
    let mut rest = before;
    while let Some(a) = rest.find("```") {
        no_fences.push_str(&rest[..a]);
        match rest[a + 3..].find("```") {
            Some(b) => rest = &rest[a + 3 + b + 3..],
            None => { rest = ""; break; }
        }
    }
    no_fences.push_str(rest);
    let line = &no_fences[no_fences.rfind('\n').map_or(0, |i| i + 1)..];
    line.matches('`').count() % 2 == 1
}

/// `isInsideCode(text[..i])` for increasing `i` in one pass (desktop `codeStateScanner`).
struct CodeScanner<'a> {
    text: &'a [u8],
    j: usize,
    fence_open: bool,
    line_ticks: usize,
}

impl<'a> CodeScanner<'a> {
    fn new(text: &'a str) -> Self {
        Self { text: text.as_bytes(), j: 0, fence_open: false, line_ticks: 0 }
    }
    fn inside_at(&mut self, i: usize) -> bool {
        while self.j < i {
            if self.text[self.j..].starts_with(b"```") && self.j + 3 <= i {
                self.fence_open = !self.fence_open;
                self.j += 3;
                continue;
            }
            if !self.fence_open {
                match self.text[self.j] {
                    b'\n' => self.line_ticks = 0,
                    b'`' => self.line_ticks += 1,
                    _ => {}
                }
            }
            self.j += 1;
        }
        self.fence_open || self.line_ticks % 2 == 1
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelTrigger {
    /// The typed filter text after `#` (trailing spaces trimmed).
    pub query: String,
    /// Byte index of the `#` in the text.
    pub start: usize,
}

/// Desktop `detectChannelTrigger`: an open `#channel` query at the caret (`before` = text up to
/// the caret). The `#` must start the text or follow whitespace; the query may hold spaces but
/// no `#`, `@`, `<`, `>` or newline (at most 50 chars); not `# heading`; not inside code.
pub fn detect_channel_trigger(before: &str) -> Option<ChannelTrigger> {
    let start = before.rfind('#')?;
    let raw = &before[start + 1..];
    if raw.chars().count() > MAX_QUERY_LEN || raw.chars().any(|c| matches!(c, '@' | '<' | '>' | '\n')) {
        return None;
    }
    if start > 0 && !before[..start].chars().next_back().is_some_and(char::is_whitespace) {
        return None;
    }
    if raw.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    if is_inside_code(&before[..start]) {
        return None;
    }
    Some(ChannelTrigger { query: raw.trim_end().chars().take(MAX_QUERY_LEN).collect(), start })
}

// ── visibility + candidates ─────────────────────────────────────────────────────────

/// Desktop `canViewChannel` from the permission bits the channel list carries (unparsable fails closed).
pub fn can_view_channel(c: &Channel) -> bool {
    match c.my_permissions.parse::<u64>() {
        Ok(p) => p & ADMINISTRATOR != 0 || p & VIEW_CHANNEL != 0,
        Err(_) => false,
    }
}

/// The channels of a server a `#` link may name for this reader.
pub fn linkable(channels: &[Channel], server_id: &str) -> Vec<Channel> {
    channels.iter().filter(|c| c.server_id == server_id && matches!(c.kind.as_str(), "text" | "huddle" | "voice") && can_view_channel(c)).cloned().collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelCandidate {
    pub channel: Channel,
    pub category_name: Option<String>,
    /// `text` or `call`.
    pub group: &'static str,
}

/// Desktop `buildChannelCandidates`: sidebar order — text channels first, then Calls channels,
/// each by (category position, channel position); uncategorised sits on top. A channel in a
/// SUB-category is labelled "Parent › Sub" and sits at the sub-category's slot in its parent
/// (channelRefs.ts, branch `channel-subcategories-dividers`).
pub fn build_candidates(channels: &[Channel], categories: &[crate::servers::Category], server_id: &str) -> Vec<ChannelCandidate> {
    let find = |id: &str| categories.iter().find(|k| k.category_id == id);
    // (top-level category, sub-category) the channel sits under.
    let chain = |c: &Channel| -> (Option<&crate::servers::Category>, Option<&crate::servers::Category>) {
        let direct = c.category_id.as_deref().and_then(find);
        let parent = direct.and_then(|d| d.parent_category_id.as_deref()).filter(|p| Some(*p) != c.category_id.as_deref()).and_then(find);
        match parent { Some(p) => (Some(p), direct), None => (direct, None) }
    };
    let key = |c: &Channel| -> [i64; 4] {
        match chain(c) {
            (None, _) => [-1, c.position, 0, 0],
            (Some(t), Some(s)) => [t.position, s.position, 1, c.position],
            (Some(t), None) => [t.position, c.position, 0, 0],
        }
    };
    let mut out: Vec<ChannelCandidate> = linkable(channels, server_id).into_iter().map(|channel| {
        let category_name = match chain(&channel) {
            (Some(t), Some(s)) => Some(format!("{} › {}", t.name, s.name)),
            (Some(t), None) => Some(t.name.clone()).filter(|n| !n.is_empty()),
            _ => None,
        };
        ChannelCandidate { category_name, group: if channel.kind == "text" { "text" } else { "call" }, channel }
    }).collect();
    out.sort_by(|a, b| {
        let g = |x: &ChannelCandidate| if x.group == "text" { 0 } else { 1 };
        g(a).cmp(&g(b)).then(key(&a.channel).cmp(&key(&b.channel)))
    });
    out
}

/// Desktop `foldForMatch`: NFD, strip combining marks (U+0300-036F), then lowercase, so "jose"
/// finds "José". Exact: letters with no decomposition (ø, ł, đ) are NOT folded, as on desktop.
pub fn fold_for_match(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase()
}

/// Desktop `rankChannelCandidates`: prefix matches before substring matches, each in input order.
pub fn rank_candidates(candidates: &[ChannelCandidate], raw_query: &str, limit: usize) -> Vec<ChannelCandidate> {
    let q = fold_for_match(raw_query);
    let q = q.trim();
    if q.is_empty() {
        return candidates.iter().take(limit).cloned().collect();
    }
    let (mut prefix, mut contains) = (Vec::new(), Vec::new());
    for c in candidates {
        let f = fold_for_match(&c.channel.name);
        if f.starts_with(q) { prefix.push(c.clone()); } else if f.contains(q) { contains.push(c.clone()); }
    }
    prefix.extend(contains);
    prefix.truncate(limit);
    prefix
}

// ── wire: refs <-> text ─────────────────────────────────────────────────────────────

/// Desktop `sanitizeChannelRefs`: only well-formed entries (a sender controls this array).
pub fn sanitize_refs(raw: &Value) -> Vec<ChannelRef> {
    let mut out: Vec<ChannelRef> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    for r in raw.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        if out.len() >= MAX_CHANNEL_REFS { break; }
        let (Some(id), Some(name)) = (r.get("id").and_then(Value::as_str), r.get("name").and_then(Value::as_str)) else { continue };
        // Lengths are UTF-16 units on desktop.
        if id.is_empty() || id.len() > MAX_REF_ID_LEN || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { continue; }
        if name.is_empty() || name.encode_utf16().count() > MAX_REF_NAME_LEN || name.contains(['\r', '\n']) { continue; }
        if !names.insert(name.to_owned()) { continue; }
        out.push(ChannelRef { id: id.into(), name: name.into() });
    }
    out
}

fn is_name_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '<' | '>' | '@' | '\'' | '"' | '!' | '?' | '.' | ',' | ';' | ':' | ')' | ']' | '}')
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelRefSpan {
    /// Byte index of the `#`.
    pub start: usize,
    /// Byte index just past the name.
    pub end: usize,
    pub id: String,
    pub name: String,
}

/// Desktop `findChannelRefSpans`: where each ref's `#name` appears — the `#` at the start or
/// after whitespace, not inside code, the exact (case-sensitive) name, then the end of the text
/// or a boundary character. Longest name first.
pub fn find_spans(text: &str, refs: &[ChannelRef]) -> Vec<ChannelRefSpan> {
    if text.is_empty() || refs.is_empty() { return vec![]; }
    let mut by_len: Vec<&ChannelRef> = refs.iter().collect();
    by_len.sort_by_key(|r| std::cmp::Reverse(r.name.encode_utf16().count()));
    let mut spans: Vec<ChannelRefSpan> = Vec::new();
    let mut code = CodeScanner::new(text);
    let mut i = 0;
    while let Some(off) = text[i..].find('#') {
        if spans.len() >= MAX_CHANNEL_REF_SPANS { break; }
        let at = i + off;
        i = at + 1;
        if at > 0 && !text[..at].chars().next_back().is_some_and(char::is_whitespace) { continue; }
        for r in &by_len {
            if !text[at + 1..].starts_with(r.name.as_str()) { continue; }
            let end = at + 1 + r.name.len();
            if text[end..].chars().next().is_some_and(|c| !is_name_end(c)) { continue; }
            if code.inside_at(at) { break; }
            spans.push(ChannelRefSpan { start: at, end, id: r.id.clone(), name: r.name.clone() });
            i = end;
            break;
        }
    }
    spans
}

/// Desktop `collectChannelRefs`: the refs to send with `text`, from the composer's name → id
/// map. Only names still present as a link are kept; order = first appearance; max 25.
pub fn collect_refs(text: &str, name_to_id: &BTreeMap<String, String>) -> Vec<ChannelRef> {
    let refs: Vec<ChannelRef> = name_to_id.iter().map(|(n, i)| ChannelRef { id: i.clone(), name: n.clone() }).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for s in find_spans(text, &refs) {
        if !seen.insert(s.name.clone()) { continue; }
        out.push(ChannelRef { id: s.id, name: s.name });
        if out.len() >= MAX_CHANNEL_REFS { break; }
    }
    out
}

/// Desktop `channelRefNameMap`: name → id from a received message, to seed an edit.
pub fn ref_name_map(raw: &Value) -> BTreeMap<String, String> {
    sanitize_refs(raw).into_iter().map(|r| (r.name, r.id)).collect()
}

pub fn refs_json(refs: &[ChannelRef]) -> Value {
    Value::Array(refs.iter().map(|r| json!({ "id": r.id, "name": r.name })).collect())
}

// ── render ──────────────────────────────────────────────────────────────────────────

/// A run of message text for display: any ordinary segment, or a `#channel` link.
#[derive(Debug, Clone, PartialEq)]
pub enum RichSegment {
    Plain(Segment),
    ChannelRef { id: String, name: String },
}

/// Desktop's renderer: the message's text segments (mentions, emoji tokens) with each channel-ref
/// span lying wholly inside a plain run cut out as a `ChannelRef` (a span crossing a token edge
/// stays text). Spans are found on the whole text, like `renderBody` does.
pub fn rich_segments(text: &str, me: Option<&str>, refs: &[ChannelRef]) -> Vec<RichSegment> {
    let plain = crate::text::segments(text, me);
    if refs.is_empty() {
        return plain.into_iter().map(RichSegment::Plain).collect();
    }
    let spans = find_spans(text, refs);
    if spans.is_empty() {
        return plain.into_iter().map(RichSegment::Plain).collect();
    }
    // Each Text segment is a verbatim slice of `text`; recover its offset by walking the segments.
    let mut out = Vec::new();
    let mut at = 0usize;
    for seg in plain {
        match seg {
            Segment::Text(t) => {
                let (from, to) = (at, at + t.len());
                at = to;
                let mut cursor = from;
                for s in spans.iter().filter(|s| s.start >= from && s.end <= to) {
                    if s.start > cursor { out.push(RichSegment::Plain(Segment::Text(text[cursor..s.start].to_owned()))); }
                    out.push(RichSegment::ChannelRef { id: s.id.clone(), name: s.name.clone() });
                    cursor = s.end;
                }
                if to > cursor { out.push(RichSegment::Plain(Segment::Text(text[cursor..to].to_owned()))); }
            }
            other => {
                // A pill's source length: re-find it in the source by scanning forward.
                at += pill_len(&text[at..], &other);
                out.push(RichSegment::Plain(other));
            }
        }
    }
    out
}

/// Bytes the source text spent on a non-text segment starting at `s`.
fn pill_len(s: &str, seg: &Segment) -> usize {
    match seg {
        Segment::UserMention { id: None, label, .. } => label.len() + 1, // @everyone / @here
        _ => s.find('>').map_or(s.len(), |e| e + 1),
    }
}

// ── view ────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct PillView {
    /// Text shown after the `#`.
    pub label: String,
    /// The visible channel's id when the pill can be tapped.
    pub channel_id: Option<String>,
    /// Hover / long-press text.
    pub title: String,
    /// `text`, `call` (a voice / huddle channel) or `neutral`.
    pub kind: &'static str,
}

/// Desktop `resolveChannelRef` + `channelPillView`. `visible` = None while the reader's channel
/// list for this server is not loaded (pending: the stored name, inert).
pub fn pill_view(r: &ChannelRef, visible: Option<&[Channel]>) -> PillView {
    let Some(list) = visible else {
        return PillView { label: r.name.clone(), channel_id: None, title: r.name.clone(), kind: "neutral" };
    };
    match list.iter().find(|c| c.channel_id == r.id) {
        Some(ch) => {
            let is_call = ch.kind != "text";
            let topic = ch.topic.as_deref().map(str::trim).filter(|t| !t.is_empty());
            PillView {
                label: ch.name.clone(),
                channel_id: Some(ch.channel_id.clone()),
                title: topic.map(str::to_owned).unwrap_or_else(|| if is_call { format!("Calls channel {}", ch.name) } else { format!("Channel {}", ch.name) }),
                kind: if is_call { "call" } else { "text" },
            }
        }
        None => PillView {
            label: UNAVAILABLE_CHANNEL_LABEL.into(),
            channel_id: None,
            title: "You can't view this channel, or it no longer exists".into(),
            kind: "neutral",
        },
    }
}

// ── the composer's picks ────────────────────────────────────────────────────────────

/// name → id picked from the `#` list, per conversation, until the next send (desktop's
/// `channelRefMapRef`). Process-local on purpose: a draft that outlives the app is re-picked.
fn picks() -> &'static Mutex<HashMap<String, BTreeMap<String, String>>> {
    static P: OnceLock<Mutex<HashMap<String, BTreeMap<String, String>>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn note_pick(conversation_id: &str, name: &str, id: &str) {
    picks().lock().unwrap().entry(conversation_id.to_owned()).or_default().insert(name.to_owned(), id.to_owned());
}

pub fn take_picks(conversation_id: &str) -> BTreeMap<String, String> {
    picks().lock().unwrap().remove(conversation_id).unwrap_or_default()
}

pub fn peek_picks(conversation_id: &str) -> BTreeMap<String, String> {
    picks().lock().unwrap().get(conversation_id).cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: &str, name: &str, kind: &str, perms: &str, pos: i64, cat: Option<&str>) -> Channel {
        Channel { channel_id: id.into(), server_id: "s1".into(), kind: kind.into(), name: name.into(), position: pos, my_permissions: perms.into(), category_id: cat.map(str::to_owned), ..Default::default() }
    }
    fn r(id: &str, name: &str) -> ChannelRef { ChannelRef { id: id.into(), name: name.into() } }

    #[test]
    fn trigger_rules() {
        let t = |s: &str| detect_channel_trigger(s).map(|t| (t.query, t.start));
        assert_eq!(t("see #mem"), Some(("mem".into(), 4)));
        assert_eq!(t("#"), Some(("".into(), 0)));
        assert_eq!(t("see #gen chat "), Some(("gen chat".into(), 4)));
        // Glued: C#, issue#12, anchors never open it.
        assert_eq!(t("C#"), None);
        assert_eq!(t("issue#12"), None);
        assert_eq!(t("example.com/#anchor"), None);
        // `# heading`, forbidden characters, newline, over-long query.
        assert_eq!(t("# heading"), None);
        assert_eq!(t("#a@b"), None);
        assert_eq!(t("#a\nb"), None);
        assert_eq!(t(&format!("#{}", "x".repeat(51))), None);
        assert!(t(&format!("#{}", "x".repeat(50))).is_some());
        // Not inside code.
        assert_eq!(t("`code #ch"), None);
        assert_eq!(t("```\n#ch"), None);
        assert_eq!(t("`a` #ch"), Some(("ch".into(), 4)));
        assert_eq!(t("done ``` x ``` #ch"), Some(("ch".into(), 15)));
    }

    #[test]
    fn candidates_and_ranking() {
        let chans = vec![
            ch("1", "general", "text", "65536", 0, None),
            ch("2", "memes", "text", "65536", 1, Some("c1")),
            ch("3", "Lounge", "voice", "65536", 0, None),
            ch("4", "secret", "text", "0", 2, None),
            ch("5", "admin-only", "text", "1", 3, None),
            ch("6", "bad", "text", "xyz", 4, None),
            Channel { server_id: "other".into(), ..ch("7", "elsewhere", "text", "65536", 0, None) },
        ];
        let cats = vec![crate::servers::Category { category_id: "c1".into(), name: "Fun".into(), kind: "text".into(), position: 1, icon_name: None, ..Default::default() }];
        let c = build_candidates(&chans, &cats, "s1");
        let names: Vec<&str> = c.iter().map(|c| c.channel.name.as_str()).collect();
        // Hidden (no VIEW), unparsable perms and other servers never appear; text before calls;
        // uncategorised (-1) before the category at position 1; admin counts as viewing.
        assert_eq!(names, vec!["general", "admin-only", "memes", "Lounge"]);
        assert_eq!(c[2].category_name.as_deref(), Some("Fun"));
        assert_eq!(c[3].group, "call");
        let rank = |q: &str| rank_candidates(&c, q, 10).into_iter().map(|c| c.channel.name).collect::<Vec<_>>();
        assert_eq!(rank(""), vec!["general", "admin-only", "memes", "Lounge"]);
        assert_eq!(rank("m"), vec!["memes", "admin-only"]);
        assert_eq!(rank("ge"), vec!["general", "Lounge"]);
        assert_eq!(rank("e"), vec!["general", "memes", "Lounge"]);
        assert_eq!(rank("LOUN"), vec!["Lounge"]);
        assert_eq!(rank_candidates(&c, "", 2).len(), 2);
        assert_eq!(fold_for_match("José ÅNGSTRÖM"), "jose angstrom");
        // Decomposed input folds the same as precomposed; undecomposable letters stay (desktop NFD).
        assert_eq!(fold_for_match("Jose\u{301} Ørsted Łukasz Ǻ"), "jose ørsted łukasz a");
    }

    /// Desktop channelRefs.subcategories.test.ts: breadcrumb + sidebar order through a sub-category.
    #[test]
    fn sub_category_channels_get_a_breadcrumb_and_sit_at_its_slot() {
        let cat = |id: &str, name: &str, pos: i64, parent: Option<&str>| crate::servers::Category { category_id: id.into(), name: name.into(), kind: "text".into(), position: pos, parent_category_id: parent.map(Into::into), ..Default::default() };
        let cats = vec![cat("CRAFT", "Crafting", 1000, None), cat("WOOD", "Woodworking", 2000, Some("CRAFT")), cat("EVENTS", "Events", 2000, None)];
        let chans = vec![
            ch("joinery", "joinery", "text", "65536", 1000, Some("WOOD")),
            ch("crafting", "crafting", "text", "65536", 1000, Some("CRAFT")),
            ch("late", "late", "text", "65536", 3000, Some("CRAFT")),
            ch("build", "build", "text", "65536", 1000, Some("EVENTS")),
            ch("welcome", "welcome", "text", "65536", 1000, None),
        ];
        let c = build_candidates(&chans, &cats, "s1");
        let order: Vec<&str> = c.iter().map(|x| x.channel.channel_id.as_str()).collect();
        assert_eq!(order, ["welcome", "crafting", "joinery", "late", "build"]);
        assert_eq!(c[2].category_name.as_deref(), Some("Crafting › Woodworking"));
        assert_eq!(c[1].category_name.as_deref(), Some("Crafting"));
    }

    #[test]
    fn sanitize_follows_the_caps() {
        let raw = json!([
            {"id": "abc-123", "name": "memes"},
            {"id": "abc-123", "name": "memes"},          // duplicate name
            {"id": "bad id", "name": "x"},               // id charset
            {"id": "", "name": "x"},
            {"id": "ok", "name": ""},
            {"id": "ok", "name": "a\nb"},                // line break
            {"id": "ok", "name": "y".repeat(101)},
            {"id": 5, "name": "z"},
            "junk",
            {"id": "i2", "name": "general chat"},
        ]);
        assert_eq!(sanitize_refs(&raw), vec![r("abc-123", "memes"), r("i2", "general chat")]);
        assert!(sanitize_refs(&json!("x")).is_empty());
        let many: Vec<Value> = (0..40).map(|i| json!({"id": format!("i{i}"), "name": format!("n{i}")})).collect();
        assert_eq!(sanitize_refs(&Value::Array(many)).len(), MAX_CHANNEL_REFS);
    }

    #[test]
    fn spans_match_desktop_rules() {
        let refs = vec![r("1", "memes"), r("2", "general"), r("3", "general chat")];
        let f = |t: &str| find_spans(t, &refs).into_iter().map(|s| (s.start, s.end, s.id)).collect::<Vec<_>>();
        assert_eq!(f("go #memes!"), vec![(3, 9, "1".into())]);
        assert_eq!(f("#memes"), vec![(0, 6, "1".into())]);
        // Boundary: `#memes-archive` and `#memesX` are not `#memes`.
        assert!(f("#memes-archive").is_empty());
        assert!(f("#memesx").is_empty());
        // The `#` must start the text or follow whitespace; the name is case-sensitive.
        assert!(f("a#memes").is_empty());
        assert!(f("#Memes").is_empty());
        // Longest first: `#general chat` beats `#general`.
        assert_eq!(f("in #general chat now"), vec![(3, 16, "3".into())]);
        assert_eq!(f("in #general now"), vec![(3, 11, "2".into())]);
        // Not inside code.
        assert!(f("`#memes`").is_empty());
        assert!(f("```\n#memes\n```").is_empty());
        assert_eq!(f("`x` #memes"), vec![(4, 10, "1".into())]);
        // Two links, in order.
        assert_eq!(f("#memes and #general."), vec![(0, 6, "1".into()), (11, 19, "2".into())]);
        assert!(find_spans("", &refs).is_empty());
        assert!(find_spans("#memes", &[]).is_empty());
        // The span cap.
        assert_eq!(find_spans(&"#memes ".repeat(600), &refs).len(), MAX_CHANNEL_REF_SPANS);
    }

    #[test]
    fn collect_keeps_only_names_still_in_the_text() {
        let mut m = BTreeMap::new();
        m.insert("memes".to_string(), "1".to_string());
        m.insert("general".to_string(), "2".to_string());
        let got = collect_refs("hi #general and #general and #memes", &m);
        assert_eq!(got, vec![r("2", "general"), r("1", "memes")]);
        assert!(collect_refs("no links", &m).is_empty());
        // Deleting the `#name` from the draft drops its ref.
        assert_eq!(collect_refs("only #memes", &m), vec![r("1", "memes")]);
        assert_eq!(ref_name_map(&json!([{"id":"9","name":"x"}, {"id":"bad id","name":"y"}])).get("x").map(String::as_str), Some("9"));
    }

    #[test]
    fn rich_segments_cut_links_out_of_plain_runs() {
        let refs = vec![r("1", "memes")];
        let segs = rich_segments("hey <@u:7:Al> see #memes, @everyone #memes", Some("9"), &refs);
        assert_eq!(segs, vec![
            RichSegment::Plain(Segment::Text("hey ".into())),
            RichSegment::Plain(Segment::UserMention { id: Some("7".into()), label: "Al".into(), me: false }),
            RichSegment::Plain(Segment::Text(" see ".into())),
            RichSegment::ChannelRef { id: "1".into(), name: "memes".into() },
            RichSegment::Plain(Segment::Text(", ".into())),
            RichSegment::Plain(Segment::UserMention { id: None, label: "everyone".into(), me: true }),
            RichSegment::Plain(Segment::Text(" ".into())),
            RichSegment::ChannelRef { id: "1".into(), name: "memes".into() },
        ]);
        // No refs: identical to the plain segments.
        assert_eq!(rich_segments("a #memes", None, &[]), vec![RichSegment::Plain(Segment::Text("a #memes".into()))]);
        // Unicode text before a link keeps byte offsets right.
        let segs = rich_segments("é 😀 #memes", None, &refs);
        assert_eq!(segs[1], RichSegment::ChannelRef { id: "1".into(), name: "memes".into() });
    }

    #[test]
    fn pills_resolve_by_id_and_never_leak_hidden_channels() {
        let visible = vec![
            Channel { topic: Some(" Dank ".into()), ..ch("1", "memes-renamed", "text", "65536", 0, None) },
            ch("2", "Lounge", "voice", "65536", 1, None),
        ];
        let v = pill_view(&r("1", "memes"), Some(&visible));
        assert_eq!((v.label.as_str(), v.channel_id.as_deref(), v.title.as_str(), v.kind), ("memes-renamed", Some("1"), "Dank", "text"));
        let v = pill_view(&r("2", "x"), Some(&visible));
        assert_eq!((v.kind, v.title.as_str()), ("call", "Calls channel Lounge"));
        // Private and deleted are indistinguishable, and the stored name never shows.
        let hidden = pill_view(&r("99", "secret-plans"), Some(&visible));
        assert_eq!((hidden.label.as_str(), hidden.channel_id, hidden.kind), ("unknown-channel", None, "neutral"));
        // Not loaded yet: the stored name, inert.
        let pending = pill_view(&r("99", "secret-plans"), None);
        assert_eq!((pending.label.as_str(), pending.channel_id), ("secret-plans", None));
    }

    #[test]
    fn picks_are_taken_once() {
        note_pick("conv-x", "memes", "1");
        assert_eq!(peek_picks("conv-x").len(), 1);
        assert_eq!(take_picks("conv-x").get("memes").map(String::as_str), Some("1"));
        assert!(take_picks("conv-x").is_empty());
    }
}
