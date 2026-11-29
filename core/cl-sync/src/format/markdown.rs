//! Desktop `utils/formatting/markdown.ts` (staging 105af76b), ported line for line.
//!
//! Message text is sender-controlled, so this is a trust boundary: the output is a tree of plain
//! values (never markup), and every closing delimiter is found through tables precomputed in one
//! pass, so the work stays linear-ish on hostile input (see the adversarial tests).
//!
//! Everything works on UTF-16 code units, exactly as the JavaScript does: offsets, the "word
//! character" test on a single unit (a lone surrogate is not a letter), and the 32-unit language
//! cap all agree with desktop by construction. `test-vectors/formatting-markdown.json` holds
//! desktop's own parse of ~1 500 inputs and is compared tree for tree.

use std::collections::HashMap;
use std::sync::OnceLock;

/// How deep emphasis / spoiler / link nesting goes before the rest is plain text.
pub const MAX_INLINE_DEPTH: usize = 8;
/// How deep a list nests; deeper items join the deepest list.
pub const MAX_LIST_DEPTH: usize = 6;
/// Size spans honoured per message; past it the text keeps the size around it.
pub const MAX_SIZE_SPANS: usize = 200;
const SIZE_OPEN_LEN: usize = 7;
const SIZE_CLOSE_LEN: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SizeTag { Small, Large }

impl SizeTag {
    pub fn id(self) -> &'static str { match self { SizeTag::Small => "small", SizeTag::Large => "large" } }
    pub fn from_id(s: &str) -> Option<SizeTag> { match s { "small" => Some(SizeTag::Small), "large" => Some(SizeTag::Large), _ => None } }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind { Masked, Angle }

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Strong(Vec<Inline>),
    Em(Vec<Inline>),
    U(Vec<Inline>),
    Strike(Vec<Inline>),
    Spoiler(Vec<Inline>),
    Size { size: SizeTag, c: Vec<Inline> },
    Code(String),
    /// `clipped`: only the first lines, in a long message's collapsed preview.
    CodeBlock { lang: Option<String>, v: String, clipped: bool },
    Link { url: String, kind: LinkKind, c: Vec<Inline> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem { pub c: Vec<Inline>, pub sub: Option<ListBlock> }

#[derive(Debug, Clone, PartialEq)]
pub struct ListBlock { pub ordered: bool, pub start: u64, pub items: Vec<ListItem> }

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// `pad`: the paragraph ends in a blank line that a block follows.
    Para { c: Vec<Inline>, pad: bool },
    Heading { level: u8, c: Vec<Inline> },
    Subtext { c: Vec<Inline> },
    Quote { c: Vec<Block> },
    List(ListBlock),
}

// ── Source spans (the composer's live styling) ──────────────────────────────

/// What a stretch of the SOURCE text is, for styling the composer field in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SrcStyle {
    Bold, Italic, Underline, Strike, Spoiler, Code, CodeBlock, Link, Small, Large,
    Heading1, Heading2, Heading3, Subtext, Quote,
    /// Syntax: delimiters, escapes' backslash, a link's `](url)`, block prefixes. Drawn faint.
    Marker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SrcSpan { pub start: usize, pub end: usize, pub style: SrcStyle }

// ── Character classes (on UTF-16 units) ─────────────────────────────────────

fn word_re() -> &'static regex::Regex {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[\p{L}\p{N}]$").unwrap())
}

pub(crate) fn is_word_unit(c: Option<u16>) -> bool {
    let Some(c) = c else { return false };
    if (48..=57).contains(&c) || (65..=90).contains(&c) || (97..=122).contains(&c) { return true; }
    if c <= 127 { return false; }
    match char::from_u32(c as u32) {
        Some(ch) => { let mut b = [0u8; 4]; word_re().is_match(ch.encode_utf8(&mut b)) }
        None => false, // a lone surrogate
    }
}

fn is_space(c: Option<u16>) -> bool {
    matches!(c, None | Some(0x20) | Some(0x09) | Some(0x0a) | Some(0x0d) | Some(0xa0))
}

/// JavaScript's `\s`.
pub(crate) fn js_space(c: u16) -> bool {
    matches!(c, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

fn escapable(c: u16) -> bool {
    matches!(c, 0x21..=0x2f | 0x3a..=0x40 | 0x5b..=0x60 | 0x7b..=0x7e)
}

fn starts_with(s: &[u16], i: usize, pat: &str) -> bool {
    let mut k = i;
    for b in pat.bytes() {
        if k >= s.len() || s[k] != b as u16 { return false; }
        k += 1;
    }
    true
}

fn index_of(s: &[u16], pat: &str, from: usize) -> Option<usize> {
    let p: Vec<u16> = pat.encode_utf16().collect();
    if p.is_empty() { return Some(from.min(s.len())); }
    if s.len() < p.len() { return None; }
    let mut i = from;
    while i + p.len() <= s.len() {
        if s[i] == p[0] && s[i..i + p.len()] == p[..] { return Some(i); }
        i += 1;
    }
    None
}

pub(crate) fn utf16(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
pub(crate) fn string(u: &[u16]) -> String { String::from_utf16_lossy(u) }

const STAR: u16 = b'*' as u16;
const UNDER: u16 = b'_' as u16;
const TILDE: u16 = b'~' as u16;
const PIPE: u16 = b'|' as u16;
const TICK: u16 = b'`' as u16;
const BSL: u16 = b'\\' as u16;
const LBR: u16 = b'[' as u16;
const RBR: u16 = b']' as u16;
const NL: u16 = b'\n' as u16;

// ── Mention / emoji tokens (desktop mentionTokens.ts findMentionTokens) ─────

/// `<@u:id:label>`, `<@r:id:label>`, `<:name:id>`, `@everyone`, `@here`: left to right,
/// non-overlapping, the matches of desktop's MENTION_TOKEN_RE. Every quantifier is bounded, so
/// each position costs at most ~200 steps.
pub(crate) fn find_tokens(s: &[u16]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let n = s.len();
    let mut i = 0;
    while i < n {
        let c = s[i];
        let hit = if c == b'<' as u16 {
            if starts_with(s, i, "<@u:") || starts_with(s, i, "<@r:") { tok_body(s, i + 4) } else { None }
                .or_else(|| if starts_with(s, i, "<:") { tok_body(s, i + 2) } else { None })
        } else if c == b'@' as u16 {
            if starts_with(s, i, "@everyone") { Some(i + 9) } else if starts_with(s, i, "@here") { Some(i + 5) } else { None }
        } else { None };
        match hit {
            Some(end) => { out.push((i, end)); i = end; }
            None => i += 1,
        }
    }
    out
}

/// `[^:>]{1,64}:[^>]{1,128}>` from `at`; the end (exclusive) of the whole token.
fn tok_body(s: &[u16], at: usize) -> Option<usize> {
    let mut j = at;
    while j < s.len() && j - at < 65 && s[j] != b':' as u16 && s[j] != b'>' as u16 { j += 1; }
    let id = j - at;
    if id == 0 || id > 64 || j >= s.len() || s[j] != b':' as u16 { return None; }
    let ls = j + 1;
    let mut k = ls;
    while k < s.len() && k - ls < 129 && s[k] != b'>' as u16 { k += 1; }
    let lab = k - ls;
    if lab == 0 || lab > 128 || k >= s.len() { return None; }
    Some(k + 1)
}

// ── Prepass ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum D { Star, Under, Tilde, Pipe }
impl D {
    fn of(c: u16) -> Option<D> { match c { STAR => Some(D::Star), UNDER => Some(D::Under), TILDE => Some(D::Tilde), PIPE => Some(D::Pipe), _ => None } }
    fn idx(self) -> usize { self as usize }
    fn unit(self) -> u16 { [STAR, UNDER, TILDE, PIPE][self as usize] }
}

#[derive(Clone, Copy)]
struct Run { start: usize, end: usize }

struct CodeHit { end: usize, node: Inline }

struct Prepass<'a> {
    src: &'a [u16],
    starts: Vec<bool>,
    token_end: HashMap<usize, usize>,
    code: HashMap<usize, CodeHit>,
    url: HashMap<usize, usize>,
    angle: HashMap<usize, (usize, String)>,
    target: HashMap<usize, (usize, String)>,
    escaped: Vec<bool>,
    size_close: [Vec<usize>; 2],
    runs: [Vec<Run>; 4],
    run_at: Vec<i32>,
    /// next_valid[c][k-1][r]
    next_valid: [[Vec<i32>; 3]; 4],
}

fn at(s: &[u16], i: isize) -> Option<u16> { if i < 0 { None } else { s.get(i as usize).copied() } }

fn closer_ok(c: D, k: usize, len: usize, before: Option<u16>, after: Option<u16>) -> bool {
    if len < k { return false; }
    match c {
        D::Star => if k == 1 { len % 2 == 1 && !is_space(before) } else { true },
        D::Under => {
            if k == 1 { return len % 2 == 1 && !is_space(before) && !is_word_unit(after); }
            if k == 3 { return !is_word_unit(after); }
            true
        }
        _ => k == 2,
    }
}

fn opener_ok(src: &[u16], c: D, k: usize, i: usize, to: usize) -> bool {
    if i + k >= to { return false; }
    let next = src.get(i + k).copied();
    if c == D::Star { return k != 1 || !is_space(next); }
    if c == D::Under && (k == 1 || k == 3) { return !is_word_unit(at(src, i as isize - 1)) && !is_space(next); }
    true
}

fn kinds_for(c: D, len: usize) -> &'static [usize] {
    if c == D::Tilde || c == D::Pipe { return if len >= 2 { &[2] } else { &[] }; }
    match len { 1 => &[1], 2 => &[2], _ => &[3, 2, 1] }
}

fn lower_bound(arr: &[usize], x: usize) -> usize {
    arr.partition_point(|&v| v < x)
}

fn strip_code_span(v: &[u16]) -> &[u16] {
    if v.len() >= 2 && v[0] == 0x20 && v[v.len() - 1] == 0x20 && !v.iter().all(|&c| js_space(c)) { &v[1..v.len() - 1] } else { v }
}

fn trim_nl(v: &[u16]) -> &[u16] {
    let mut s = 0;
    let mut e = v.len();
    while s < e && v[s] == NL { s += 1; }
    while e > s && v[e - 1] == NL { e -= 1; }
    &v[s..e]
}

/// `^([A-Za-z0-9_+\-.#]{1,32})\n`: the language length (without the newline).
fn lang_prefix(content: &[u16]) -> Option<usize> {
    let mut j = 0;
    while j < content.len() && j < 33 {
        let c = content[j];
        let ok = matches!(c, 0x30..=0x39 | 0x41..=0x5a | 0x61..=0x7a) || [b'_', b'+', b'-', b'.', b'#'].iter().any(|&b| b as u16 == c);
        if !ok { break; }
        j += 1;
    }
    (j >= 1 && j <= 32 && content.get(j) == Some(&NL)).then_some(j)
}

fn code_block_node(content: &[u16]) -> Option<Inline> {
    if let Some(l) = lang_prefix(content) {
        let body = trim_nl(&content[l + 1..]);
        if !body.is_empty() {
            return Some(Inline::CodeBlock { lang: Some(string(&content[..l]).to_lowercase()), v: string(body), clipped: false });
        }
    }
    let body = trim_nl(content);
    if body.is_empty() { return None; }
    Some(Inline::CodeBlock { lang: None, v: string(body), clipped: false })
}

/// `https?://[^\s<>"{}|\\^`[\]]+` from `i`: the end.
fn url_end(s: &[u16], i: usize) -> Option<usize> {
    let mut j = if starts_with(s, i, "https://") { i + 8 } else if starts_with(s, i, "http://") { i + 7 } else { return None };
    let st = j;
    while j < s.len() {
        let c = s[j];
        if js_space(c) || [b'<', b'>', b'"', b'{', b'}', b'|', b'\\', b'^', b'`', b'[', b']'].iter().any(|&b| b as u16 == c) { break; }
        j += 1;
    }
    (j > st).then_some(j)
}

fn url_trailing(c: u16) -> bool {
    [b'.', b',', b':', b';', b'!', b'?', b'\'', b'"', b')', b'*', b'_', b'~', b'|'].iter().any(|&b| b as u16 == c)
}

/// `<(https?://[^\s<>]+)>` at `i`: (end, url).
fn angle_at(s: &[u16], i: usize) -> Option<(usize, String)> {
    if s.get(i) != Some(&(b'<' as u16)) { return None; }
    let st = i + 1;
    let mut j = if starts_with(s, st, "https://") { st + 8 } else if starts_with(s, st, "http://") { st + 7 } else { return None };
    let body = j;
    while j < s.len() && !js_space(s[j]) && s[j] != b'<' as u16 && s[j] != b'>' as u16 { j += 1; }
    if j == body || s.get(j) != Some(&(b'>' as u16)) { return None; }
    Some((j + 1, string(&s[st..j])))
}

/// `\]\([ \t]*<?(https://[^\s<>()]+(?:\([^\s<>()]*\)[^\s<>()]*)*)>?[ \t]*\)` at `i`.
fn target_at(s: &[u16], i: usize) -> Option<(usize, String)> {
    let cls = |c: u16| !js_space(c) && c != b'<' as u16 && c != b'>' as u16 && c != b'(' as u16 && c != b')' as u16;
    if s.get(i) != Some(&RBR) || s.get(i + 1) != Some(&(b'(' as u16)) { return None; }
    let mut j = i + 2;
    while j < s.len() && (s[j] == 0x20 || s[j] == 0x09) { j += 1; }
    if s.get(j) == Some(&(b'<' as u16)) { j += 1; }
    if !starts_with(s, j, "https://") { return None; }
    let us = j;
    j += 8;
    let b = j;
    while j < s.len() && cls(s[j]) { j += 1; }
    if j == b { return None; }
    loop {
        if s.get(j) != Some(&(b'(' as u16)) { break; }
        let mut k = j + 1;
        while k < s.len() && cls(s[k]) { k += 1; }
        if s.get(k) != Some(&(b')' as u16)) { break; }
        k += 1;
        while k < s.len() && cls(s[k]) { k += 1; }
        j = k;
    }
    let ue = j;
    if s.get(j) == Some(&(b'>' as u16)) { j += 1; }
    while j < s.len() && (s[j] == 0x20 || s[j] == 0x09) { j += 1; }
    if s.get(j) != Some(&(b')' as u16)) { return None; }
    Some((j + 1, string(&s[us..ue])))
}

fn prepass(src: &[u16]) -> Prepass<'_> {
    let n = src.len();
    let mut starts = vec![false; n + 1];
    let mut escaped = vec![false; n + 1];
    let mut token_end = HashMap::new();
    for (s, e) in find_tokens(src) {
        token_end.insert(s, e);
        starts[s] = true;
    }

    let mut tick_by_len: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut i = 0;
    while i < n {
        if let Some(&te) = token_end.get(&i) { i = te; continue; }
        if src[i] == TICK {
            let mut j = i;
            while j < n && src[j] == TICK { j += 1; }
            tick_by_len.entry(j - i).or_default().push(i);
            i = j;
            continue;
        }
        i += 1;
    }

    let mut code: HashMap<usize, CodeHit> = HashMap::new();
    let mut in_code = vec![false; n + 1];
    let mut no_more_fence = false;
    let mut i = 0;
    while i < n {
        if let Some(&te) = token_end.get(&i) { i = te; continue; }
        let ch = src[i];
        if ch == BSL && i + 1 < n && escapable(src[i + 1]) {
            escaped[i + 1] = true;
            i += 2;
            continue;
        }
        if ch == TICK {
            let mut j = i;
            while j < n && src[j] == TICK { j += 1; }
            let len = j - i;
            if len >= 3 && !no_more_fence {
                match index_of(src, "```", i + 3) {
                    None => no_more_fence = true,
                    Some(close) => {
                        if let Some(node) = code_block_node(&src[i + 3..close]) {
                            let end = close + 3;
                            code.insert(i, CodeHit { end, node });
                            starts[i] = true;
                            for x in &mut in_code[i..end] { *x = true; }
                            i = end;
                            continue;
                        }
                    }
                }
            }
            if len <= 2 {
                if let Some(list) = tick_by_len.get(&len) {
                    let at = lower_bound(list, j);
                    if at < list.len() {
                        let cs = list[at];
                        let v = &src[j..cs];
                        if !v.is_empty() {
                            let end = cs + len;
                            code.insert(i, CodeHit { end, node: Inline::Code(string(strip_code_span(v))) });
                            starts[i] = true;
                            for x in &mut in_code[i..end] { *x = true; }
                            i = end;
                            continue;
                        }
                    }
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }

    let mut url = HashMap::new();
    let mut angle = HashMap::new();
    let mut target = HashMap::new();
    let mut runs: [Vec<Run>; 4] = Default::default();
    let mut size_close: [Vec<usize>; 2] = Default::default();
    let mut run_at = vec![-1i32; n + 1];
    let mut i = 0;
    while i < n {
        if in_code[i] { i = code.get(&i).map(|h| h.end).unwrap_or(i + 1); continue; }
        if let Some(&te) = token_end.get(&i) { i = te; continue; }
        let ch = src[i];
        if escaped[i] { i += 1; continue; }
        if ch == b'h' as u16 && (starts_with(src, i, "https://") || starts_with(src, i, "http://")) && !is_word_unit(at(src, i as isize - 1)) {
            if let Some(mut end) = url_end(src, i) {
                while end > i && url_trailing(src[end - 1]) { end -= 1; }
                if end > i {
                    url.insert(i, end);
                    starts[i] = true;
                    i = end;
                    continue;
                }
            }
        }
        if ch == b'<' as u16 && starts_with(src, i, "<http") {
            if let Some((end, u)) = angle_at(src, i) {
                angle.insert(i, (end, u));
                starts[i] = true;
                i = end;
                continue;
            }
        }
        if ch == LBR && src.get(i + 1) == Some(&(b'/' as u16)) {
            let tag = if starts_with(src, i, "[/small]") { Some(0) } else if starts_with(src, i, "[/large]") { Some(1) } else { None };
            if let Some(t) = tag { size_close[t].push(i); i += SIZE_CLOSE_LEN; continue; }
        }
        if ch == RBR && src.get(i + 1) == Some(&(b'(' as u16)) {
            if let Some((end, u)) = target_at(src, i) {
                target.insert(i, (end, u));
                i = end;
                continue;
            }
        }
        if let Some(d) = D::of(ch) {
            let mut j = i + 1;
            while j < n && src[j] == ch && !escaped[j] { j += 1; }
            let list = &mut runs[d.idx()];
            let idx = list.len() as i32;
            list.push(Run { start: i, end: j });
            for x in &mut run_at[i..j] { *x = idx; }
            i = j;
            continue;
        }
        i += 1;
    }

    let mut next_valid: [[Vec<i32>; 3]; 4] = Default::default();
    for d in [D::Star, D::Under, D::Tilde, D::Pipe] {
        let list = &runs[d.idx()];
        let ks: &[usize] = if d == D::Tilde || d == D::Pipe { &[2] } else { &[1, 2, 3] };
        for &k in ks {
            let mut arr = vec![-1i32; list.len() + 1];
            for r in (0..list.len()).rev() {
                let run = list[r];
                arr[r] = if closer_ok(d, k, run.end - run.start, at(src, run.start as isize - 1), src.get(run.end).copied()) { r as i32 } else { arr[r + 1] };
            }
            next_valid[d.idx()][k - 1] = arr;
        }
    }

    Prepass { src, starts, token_end, code, url, angle, target, escaped, size_close, runs, run_at, next_valid }
}

// ── Inline parse ────────────────────────────────────────────────────────────

struct Ctx<'m> {
    size_budget: usize,
    spans: Option<&'m mut Vec<SrcSpan>>,
}

/// Record `s..e` of a source whose units sit at `map[..]` in the original text (recording only).
fn mark(cx: &mut Ctx, map: Option<&[usize]>, s: usize, e: usize, style: SrcStyle) {
    if s >= e { return; }
    if let (Some(map), Some(spans)) = (map, cx.spans.as_deref_mut()) {
        spans.push(SrcSpan { start: map[s], end: map[e - 1] + 1, style });
    }
}

fn find_closer(pp: &Prepass, c: D, k: usize, open_run: usize, content_start: usize, to: usize) -> Option<usize> {
    let list = &pp.runs[c.idx()];
    let first = open_run + 1;
    let table = &pp.next_valid[c.idx()][k - 1];
    if !table.is_empty() && first <= list.len() {
        let r = table[first];
        if r >= 0 && list[r as usize].end <= to {
            let pos = list[r as usize].end - k;
            return (pos > content_start).then_some(pos);
        }
    }
    if to >= 1 && pp.src[to - 1] == c.unit() {
        let s = pp.run_at[to - 1];
        if s >= first as i32 {
            let run = list[s as usize];
            if run.start < to && run.end > to {
                let len = to - run.start;
                if closer_ok(c, k, len, at(pp.src, run.start as isize - 1), None) {
                    let pos = to - k;
                    return (pos > content_start).then_some(pos);
                }
            }
        }
    }
    None
}

fn wrap(c: D, k: usize, children: Vec<Inline>) -> Inline {
    match c {
        D::Tilde => Inline::Strike(children),
        D::Pipe => Inline::Spoiler(children),
        D::Star => match k { 1 => Inline::Em(children), 2 => Inline::Strong(children), _ => Inline::Strong(vec![Inline::Em(children)]) },
        D::Under => match k { 1 => Inline::Em(children), 2 => Inline::U(children), _ => Inline::U(vec![Inline::Em(children)]) },
    }
}

fn wrap_style(c: D, k: usize) -> &'static [SrcStyle] {
    match (c, k) {
        (D::Tilde, _) => &[SrcStyle::Strike],
        (D::Pipe, _) => &[SrcStyle::Spoiler],
        (D::Star, 1) | (D::Under, 1) => &[SrcStyle::Italic],
        (D::Star, 2) => &[SrcStyle::Bold],
        (D::Star, _) => &[SrcStyle::Bold, SrcStyle::Italic],
        (D::Under, 2) => &[SrcStyle::Underline],
        (D::Under, _) => &[SrcStyle::Underline, SrcStyle::Italic],
    }
}

fn size_tag_at(src: &[u16], i: usize) -> Option<SizeTag> {
    if src.get(i) != Some(&LBR) { return None; }
    if starts_with(src, i, "[small]") { return Some(SizeTag::Small); }
    if starts_with(src, i, "[large]") { return Some(SizeTag::Large); }
    None
}

fn parse_range(pp: &Prepass, cx: &mut Ctx, map: Option<&[usize]>, from: usize, to: usize, depth: usize, in_link: bool) -> Vec<Inline> {
    let src = pp.src;
    let mut out: Vec<Inline> = Vec::new();
    let mut buf: Vec<u16> = Vec::new();
    fn flush(out: &mut Vec<Inline>, buf: &mut Vec<u16>) {
        if !buf.is_empty() { out.push(Inline::Text(string(buf))); buf.clear(); }
    }
    let mut i = from;
    while i < to {
        let ch = src[i];
        if pp.starts[i] {
            if let Some(&te) = pp.token_end.get(&i) {
                if te <= to { buf.extend_from_slice(&src[i..te]); i = te; continue; }
            }
            if let Some(hit) = pp.code.get(&i) {
                if hit.end <= to {
                    if let Inline::CodeBlock { .. } = hit.node {
                        if buf.last() == Some(&NL) { buf.pop(); }
                        flush(&mut out, &mut buf);
                        out.push(hit.node.clone());
                        mark(cx, map, i, hit.end, SrcStyle::CodeBlock);
                        mark(cx, map, i, (i + 3).min(hit.end), SrcStyle::Marker);
                        mark(cx, map, hit.end - 3, hit.end, SrcStyle::Marker);
                        i = hit.end;
                        if i < to && src[i] == NL { i += 1; }
                        continue;
                    }
                    flush(&mut out, &mut buf);
                    out.push(hit.node.clone());
                    mark(cx, map, i, hit.end, SrcStyle::Code);
                    i = hit.end;
                    continue;
                }
            }
            if let Some(&ue) = pp.url.get(&i) {
                if ue <= to { buf.extend_from_slice(&src[i..ue]); i = ue; continue; }
            }
            if let Some((ae, au)) = pp.angle.get(&i) {
                if *ae <= to {
                    if in_link { buf.extend_from_slice(&src[i..*ae]); i = *ae; continue; }
                    flush(&mut out, &mut buf);
                    out.push(Inline::Link { url: au.clone(), kind: LinkKind::Angle, c: vec![Inline::Text(au.clone())] });
                    mark(cx, map, i, *ae, SrcStyle::Link);
                    i = *ae;
                    continue;
                }
            }
        }
        if ch == BSL && i + 1 < to && pp.escaped[i + 1] {
            buf.push(src[i + 1]);
            mark(cx, map, i, i + 1, SrcStyle::Marker);
            i += 2;
            continue;
        }
        if ch == LBR && depth < MAX_INLINE_DEPTH {
            if let Some(tag) = size_tag_at(src, i) {
                let list = &pp.size_close[if tag == SizeTag::Small { 0 } else { 1 }];
                let a = lower_bound(list, i + SIZE_OPEN_LEN);
                if a < list.len() {
                    let close = list[a];
                    if close > i + SIZE_OPEN_LEN && close + SIZE_CLOSE_LEN <= to {
                        flush(&mut out, &mut buf);
                        let kids = parse_range(pp, cx, map, i + SIZE_OPEN_LEN, close, depth + 1, in_link);
                        if cx.size_budget > 0 {
                            cx.size_budget -= 1;
                            out.push(Inline::Size { size: tag, c: kids });
                            mark(cx, map, i + SIZE_OPEN_LEN, close, if tag == SizeTag::Small { SrcStyle::Small } else { SrcStyle::Large });
                        } else {
                            out.extend(kids);
                        }
                        mark(cx, map, i, i + SIZE_OPEN_LEN, SrcStyle::Marker);
                        mark(cx, map, close, close + SIZE_CLOSE_LEN, SrcStyle::Marker);
                        i = close + SIZE_CLOSE_LEN;
                        continue;
                    }
                }
            }
        }
        if ch == LBR && !in_link {
            let mut j = i + 1;
            while j < to {
                let cj = src[j];
                if cj == BSL && pp.escaped[j + 1] { j += 2; continue; }
                if pp.starts[j] {
                    let ce = pp.code.get(&j).map(|h| h.end).or_else(|| pp.token_end.get(&j).copied());
                    if let Some(ce) = ce { j = ce; continue; }
                }
                if cj == RBR || cj == LBR || cj == NL { break; }
                j += 1;
            }
            let tg = if j < to && src[j] == RBR && j > i + 1 { pp.target.get(&j) } else { None };
            if let Some((te, tu)) = tg {
                if *te <= to {
                    flush(&mut out, &mut buf);
                    let c = parse_range(pp, cx, map, i + 1, j, depth + 1, true);
                    out.push(Inline::Link { url: tu.clone(), kind: LinkKind::Masked, c });
                    mark(cx, map, i + 1, j, SrcStyle::Link);
                    mark(cx, map, i, i + 1, SrcStyle::Marker);
                    mark(cx, map, j, *te, SrcStyle::Marker);
                    i = *te;
                    continue;
                }
            }
        }
        if let Some(c) = D::of(ch) {
            if pp.run_at[i] >= 0 && !pp.escaped[i] {
                let run_idx = pp.run_at[i] as usize;
                let run_end = pp.runs[c.idx()][run_idx].end.min(to);
                let len = run_end - i;
                let mut matched = false;
                if depth < MAX_INLINE_DEPTH {
                    for &k in kinds_for(c, len) {
                        if !opener_ok(src, c, k, i, to) { continue; }
                        let Some(close) = find_closer(pp, c, k, run_idx, i + k, to) else { continue };
                        flush(&mut out, &mut buf);
                        let kids = parse_range(pp, cx, map, i + k, close, depth + 1, in_link);
                        out.push(wrap(c, k, kids));
                        for &st in wrap_style(c, k) { mark(cx, map, i + k, close, st); }
                        mark(cx, map, i, i + k, SrcStyle::Marker);
                        mark(cx, map, close, close + k, SrcStyle::Marker);
                        i = close + k;
                        matched = true;
                        break;
                    }
                }
                if !matched { buf.extend_from_slice(&src[i..run_end]); i = run_end; }
                continue;
            }
        }
        let mut j = i + 1;
        while j < to && !pp.starts[j] {
            let cj = src[j];
            if cj == BSL || cj == LBR || cj == STAR || cj == UNDER || cj == TILDE || cj == PIPE { break; }
            j += 1;
        }
        buf.extend_from_slice(&src[i..j]);
        i = j;
    }
    flush(&mut out, &mut buf);
    out
}

fn parse_inline_src(src: &[u16], cx: &mut Ctx, map: Option<&[usize]>) -> Vec<Inline> {
    if src.is_empty() { return Vec::new(); }
    let pp = prepass(src);
    parse_range(&pp, cx, map, 0, src.len(), 0, false)
}

/// Inline-only parse of one run of text.
pub fn parse_inline(text: &str) -> Vec<Inline> {
    let src = utf16(text);
    let mut cx = Ctx { size_budget: MAX_SIZE_SPANS, spans: None };
    parse_inline_src(&src, &mut cx, None)
}

// ── Blocks ──────────────────────────────────────────────────────────────────

/// True when this line leaves a ``` fence open (an odd number of unescaped fences).
pub(crate) fn line_toggles_fence(line: &[u16]) -> bool {
    let mut count = 0;
    let mut a = index_of(line, "```", 0);
    while let Some(x) = a {
        if x == 0 || line[x - 1] != BSL { count += 1; }
        a = index_of(line, "```", x + 3);
    }
    count % 2 == 1
}

/// `[ \t]+(\S.*)$` from `j`: where the content starts (rest of the line must have no U+2028/9).
fn ws_then_content(line: &[u16], j: usize) -> Option<usize> {
    let mut k = j;
    while k < line.len() && (line[k] == 0x20 || line[k] == 0x09) { k += 1; }
    if k == j || k >= line.len() || js_space(line[k]) { return None; }
    if line[k..].iter().any(|&c| c == 0x2028 || c == 0x2029) { return None; }
    Some(k)
}

/// `^(#{1,3})[ \t]+(\S.*)$` → (level, content start).
fn heading_line(line: &[u16]) -> Option<(u8, usize)> {
    let mut h = 0;
    while h < line.len() && line[h] == b'#' as u16 { h += 1; }
    if !(1..=3).contains(&h) { return None; }
    ws_then_content(line, h).map(|k| (h as u8, k))
}

fn subtext_line(line: &[u16]) -> Option<usize> {
    if !starts_with(line, 0, "-#") { return None; }
    ws_then_content(line, 2)
}

struct ListLine { indent: usize, ordered: bool, num: u64, content: usize }

/// `^([ \t]*)([-*]|\d{1,9}\.)[ \t]+(\S.*)$`.
fn list_line(line: &[u16]) -> Option<ListLine> {
    let mut i = 0;
    let mut indent = 0;
    while i < line.len() && (line[i] == 0x20 || line[i] == 0x09) { indent += if line[i] == 0x09 { 2 } else { 1 }; i += 1; }
    let (ordered, num, j) = if i < line.len() && (line[i] == b'-' as u16 || line[i] == STAR) {
        (false, 1, i + 1)
    } else {
        let mut d = i;
        while d < line.len() && (0x30..=0x39).contains(&line[d]) && d - i < 10 { d += 1; }
        if d == i || d - i > 9 || line.get(d) != Some(&(b'.' as u16)) { return None; }
        let num: u64 = string(&line[i..d]).parse().ok()?;
        (true, num, d + 1)
    };
    let content = ws_then_content(line, j)?;
    Some(ListLine { indent, ordered, num, content })
}

/// A piece of source with the absolute offset of each unit (span recording), or none.
struct Src<'a> { s: &'a [u16], map: Option<&'a [usize]> }

fn sub_map(map: Option<&[usize]>, s: usize, e: usize) -> Option<Vec<usize>> {
    map.map(|m| { let mut v = m[s..e].to_vec(); v.push(if e < m.len() { m[e] } else { m[m.len() - 1] + 1 }); v })
}

fn inline_of(cx: &mut Ctx, s: &[u16], map: Option<Vec<usize>>) -> Vec<Inline> {
    parse_inline_src(s, cx, map.as_deref())
}

struct ArenaList { ordered: bool, start: u64, items: Vec<(Vec<Inline>, Option<usize>)> }

fn build_list(cx: &mut Ctx, lines: Vec<(ListLine, Vec<u16>, Option<Vec<usize>>)>) -> Vec<ListBlock> {
    let mut arena: Vec<ArenaList> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new(); // (indent, list idx)
    for (ln, content, map) in lines {
        let item = (inline_of(cx, &content, map), None);
        if stack.is_empty() {
            arena.push(ArenaList { ordered: ln.ordered, start: if ln.ordered { ln.num } else { 1 }, items: vec![item] });
            roots.push(arena.len() - 1);
            stack.push((ln.indent, arena.len() - 1));
            continue;
        }
        let top = *stack.last().unwrap();
        if ln.indent > top.0 && stack.len() < MAX_LIST_DEPTH {
            let parent_list = top.1;
            let pi = arena[parent_list].items.len() - 1;
            let sub = match arena[parent_list].items[pi].1 {
                Some(sub) => { arena[sub].items.push(item); sub }
                None => {
                    arena.push(ArenaList { ordered: ln.ordered, start: if ln.ordered { ln.num } else { 1 }, items: vec![item] });
                    let sub = arena.len() - 1;
                    arena[parent_list].items[pi].1 = Some(sub);
                    sub
                }
            };
            stack.push((ln.indent, sub));
            continue;
        }
        while stack.len() > 1 && ln.indent < stack.last().unwrap().0 { stack.pop(); }
        let top = *stack.last().unwrap();
        if stack.len() == 1 && arena[top.1].ordered != ln.ordered {
            arena.push(ArenaList { ordered: ln.ordered, start: if ln.ordered { ln.num } else { 1 }, items: vec![item] });
            roots.push(arena.len() - 1);
            stack[0] = (ln.indent, arena.len() - 1);
            continue;
        }
        arena[top.1].items.push(item);
    }
    fn take(arena: &mut Vec<Option<ArenaList>>, i: usize) -> ListBlock {
        let a = arena[i].take().expect("each list is reachable once");
        ListBlock {
            ordered: a.ordered, start: a.start,
            items: a.items.into_iter().map(|(c, sub)| ListItem { c, sub: sub.map(|s| take(arena, s)) }).collect(),
        }
    }
    let mut arena: Vec<Option<ArenaList>> = arena.into_iter().map(Some).collect();
    roots.into_iter().map(|r| take(&mut arena, r)).collect()
}

fn split_lines<'a>(src: &Src<'a>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut s = 0;
    for (i, &c) in src.s.iter().enumerate() {
        if c == NL { out.push((s, i)); s = i + 1; }
    }
    out.push((s, src.s.len()));
    out
}

fn parse_blocks(src: Src, in_quote: bool, cx: &mut Ctx) -> Vec<Block> {
    let lines = split_lines(&src);
    let line = |li: usize| &src.s[lines[li].0..lines[li].1];
    let mut blocks: Vec<Block> = Vec::new();
    // A paragraph: the line range [first, last] (lines are contiguous in the source).
    let mut para: Option<(usize, usize)> = None;
    let flush = |para: &mut Option<(usize, usize)>, blocks: &mut Vec<Block>, cx: &mut Ctx| {
        if let Some((a, b)) = para.take() {
            let s = lines[a].0;
            let e = lines[b].1;
            let c = inline_of(cx, &src.s[s..e], sub_map(src.map, s, e));
            blocks.push(Block::Para { c, pad: lines[b].0 == lines[b].1 });
        }
    };
    let push_para = |para: &mut Option<(usize, usize)>, li: usize| {
        *para = Some(match *para { Some((a, _)) => (a, li), None => (li, li) });
    };
    let mark = |cx: &mut Ctx, s: usize, e: usize, st: SrcStyle| mark(cx, src.map, s, e, st);
    let mut fence_open = false;
    let mut li = 0;
    while li < lines.len() {
        let l = line(li);
        let ls = lines[li].0;
        if fence_open {
            push_para(&mut para, li);
            if line_toggles_fence(l) { fence_open = false; }
            li += 1;
            continue;
        }
        if line_toggles_fence(l) {
            push_para(&mut para, li);
            fence_open = true;
            li += 1;
            continue;
        }
        if !in_quote && (starts_with(l, 0, ">>> ") || l == utf16(">>>").as_slice()) {
            flush(&mut para, &mut blocks, cx);
            let rs = (ls + 4).min(src.s.len());
            let rs = if l.len() < 4 { lines[li].1 } else { rs };
            mark(cx, ls, rs, SrcStyle::Marker);
            mark(cx, rs, src.s.len(), SrcStyle::Quote);
            let map = sub_map(src.map, rs, src.s.len());
            let inner = parse_blocks(Src { s: &src.s[rs..], map: map.as_deref() }, true, cx);
            blocks.push(Block::Quote { c: inner });
            break;
        }
        if !in_quote && starts_with(l, 0, "> ") {
            flush(&mut para, &mut blocks, cx);
            let mut q: Vec<u16> = Vec::new();
            let mut qmap: Option<Vec<usize>> = src.map.map(|_| Vec::new());
            let mut first = true;
            while li < lines.len() && (starts_with(line(li), 0, "> ") || line(li) == utf16(">").as_slice()) {
                let (s, e) = lines[li];
                let cs = (s + 2).min(e);
                if !first { q.push(NL); if let (Some(qm), Some(m)) = (qmap.as_mut(), src.map) { qm.push(m[s - 1]); } }
                first = false;
                q.extend_from_slice(&src.s[cs..e]);
                if let (Some(qm), Some(m)) = (qmap.as_mut(), src.map) { qm.extend_from_slice(&m[cs..e]); }
                mark(cx, s, cs, SrcStyle::Marker);
                mark(cx, cs, e, SrcStyle::Quote);
                li += 1;
            }
            if let (Some(qm), Some(m)) = (qmap.as_mut(), src.map) {
                let e = lines[li - 1].1;
                qm.push(if e < m.len() { m[e] } else { m[m.len() - 1] + 1 });
            }
            let inner = parse_blocks(Src { s: &q, map: qmap.as_deref() }, true, cx);
            blocks.push(Block::Quote { c: inner });
            continue;
        }
        if let Some((level, k)) = heading_line(l) {
            flush(&mut para, &mut blocks, cx);
            mark(cx, ls, ls + k, SrcStyle::Marker);
            mark(cx, ls + k, lines[li].1, match level { 1 => SrcStyle::Heading1, 2 => SrcStyle::Heading2, _ => SrcStyle::Heading3 });
            let c = inline_of(cx, &l[k..], sub_map(src.map, ls + k, lines[li].1));
            blocks.push(Block::Heading { level, c });
            li += 1;
            continue;
        }
        if let Some(k) = subtext_line(l) {
            flush(&mut para, &mut blocks, cx);
            mark(cx, ls, ls + k, SrcStyle::Marker);
            mark(cx, ls + k, lines[li].1, SrcStyle::Subtext);
            let c = inline_of(cx, &l[k..], sub_map(src.map, ls + k, lines[li].1));
            blocks.push(Block::Subtext { c });
            li += 1;
            continue;
        }
        if list_line(l).is_some() {
            flush(&mut para, &mut blocks, cx);
            let mut items = Vec::new();
            while li < lines.len() && !line_toggles_fence(line(li)) {
                let Some(m) = list_line(line(li)) else { break };
                let (s, e) = lines[li];
                mark(cx, s, s + m.content, SrcStyle::Marker);
                let content = src.s[s + m.content..e].to_vec();
                let map = sub_map(src.map, s + m.content, e);
                items.push((m, content, map));
                li += 1;
            }
            for l in build_list(cx, items) { blocks.push(Block::List(l)); }
            continue;
        }
        push_para(&mut para, li);
        li += 1;
    }
    flush(&mut para, &mut blocks, cx);
    if let Some(Block::Para { pad, .. }) = blocks.last_mut() { *pad = false; }
    blocks
}

fn normalize_newlines(text: &str) -> Vec<u16> {
    let u = utf16(text);
    let mut out = Vec::with_capacity(u.len());
    let mut i = 0;
    while i < u.len() {
        if u[i] == 0x0d {
            out.push(NL);
            if u.get(i + 1) == Some(&NL) { i += 1; }
        } else {
            out.push(u[i]);
        }
        i += 1;
    }
    out
}

/// Parse message text into blocks (desktop `parseMessage`).
pub fn parse_message(text: &str) -> Vec<Block> {
    if text.is_empty() { return Vec::new(); }
    let src = normalize_newlines(text);
    let mut cx = Ctx { size_budget: MAX_SIZE_SPANS, spans: None };
    parse_blocks(Src { s: &src, map: None }, false, &mut cx)
}

/// The parse plus the source spans every construct covers (absolute UTF-16 offsets into `text`),
/// for styling the composer's own text in place. `\r` is treated as desktop does (CRLF → LF), but
/// offsets stay those of the ORIGINAL text.
pub fn parse_with_spans(text: &str) -> (Vec<Block>, Vec<SrcSpan>) {
    if text.is_empty() { return (Vec::new(), Vec::new()); }
    let raw = utf16(text);
    let mut src = Vec::with_capacity(raw.len());
    let mut map = Vec::with_capacity(raw.len() + 1);
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == 0x0d {
            src.push(NL);
            map.push(i);
            if raw.get(i + 1) == Some(&NL) { i += 1; }
        } else {
            src.push(raw[i]);
            map.push(i);
        }
        i += 1;
    }
    map.push(raw.len());
    let mut spans = Vec::new();
    let blocks = {
        let mut cx = Ctx { size_budget: MAX_SIZE_SPANS, spans: Some(&mut spans) };
        parse_blocks(Src { s: &src, map: Some(&map) }, false, &mut cx)
    };
    (blocks, spans)
}

/// True when the parse is a single paragraph of plain text (nothing to format).
pub fn is_plain_parse(blocks: &[Block]) -> bool {
    matches!(blocks, [Block::Para { c, .. }] if c.iter().all(|n| matches!(n, Inline::Text(_))))
}

/// Closes a ``` fence left open at the END of a cut-down preview.
pub fn close_dangling_fence(text: &str) -> String {
    let u = utf16(text);
    let mut open = false;
    let mut a = index_of(&u, "```", 0);
    while let Some(x) = a {
        if x == 0 || u[x - 1] != BSL { open = !open; }
        a = index_of(&u, "```", x + 3);
    }
    if open { format!("{text}\n```") } else { text.to_owned() }
}

// ── JSON in desktop's AST shape (test vectors) ──────────────────────────────

pub fn inline_json(nodes: &[Inline]) -> serde_json::Value {
    use serde_json::json;
    serde_json::Value::Array(nodes.iter().map(|n| match n {
        Inline::Text(v) => json!({ "t": "text", "v": v }),
        Inline::Strong(c) => json!({ "t": "strong", "c": inline_json(c) }),
        Inline::Em(c) => json!({ "t": "em", "c": inline_json(c) }),
        Inline::U(c) => json!({ "t": "u", "c": inline_json(c) }),
        Inline::Strike(c) => json!({ "t": "strike", "c": inline_json(c) }),
        Inline::Spoiler(c) => json!({ "t": "spoiler", "c": inline_json(c) }),
        Inline::Size { size, c } => json!({ "t": "size", "size": size.id(), "c": inline_json(c) }),
        Inline::Code(v) => json!({ "t": "code", "v": v }),
        Inline::CodeBlock { lang, v, clipped } => {
            let mut o = json!({ "t": "codeBlock", "lang": lang, "v": v });
            if *clipped { o["clipped"] = true.into(); }
            o
        }
        Inline::Link { url, kind, c } => json!({ "t": "link", "url": url, "kind": if *kind == LinkKind::Masked { "masked" } else { "angle" }, "c": inline_json(c) }),
    }).collect())
}

fn list_json(l: &ListBlock) -> serde_json::Value {
    serde_json::json!({
        "t": "list", "ordered": l.ordered, "start": l.start,
        "items": l.items.iter().map(|it| serde_json::json!({ "c": inline_json(&it.c), "sub": it.sub.as_ref().map(list_json) })).collect::<Vec<_>>(),
    })
}

pub fn blocks_json(blocks: &[Block]) -> serde_json::Value {
    use serde_json::json;
    serde_json::Value::Array(blocks.iter().map(|b| match b {
        Block::Para { c, pad } => json!({ "t": "para", "c": inline_json(c), "pad": pad }),
        Block::Heading { level, c } => json!({ "t": "heading", "level": level, "c": inline_json(c) }),
        Block::Subtext { c } => json!({ "t": "subtext", "c": inline_json(c) }),
        Block::Quote { c } => json!({ "t": "quote", "c": blocks_json(c) }),
        Block::List(l) => list_json(l),
    }).collect())
}
