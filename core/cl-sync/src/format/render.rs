//! The parsed tree flattened into what a phone draws (desktop `FormattedText.tsx`): blocks
//! (paragraph, heading, subtext, list item, code block) each carrying styled runs, with quotes as
//! a group id on the blocks inside them. Text runs are handed to the app's existing leaf renderer
//! (mentions, custom emoji, `#channel`, bare-URL links); masked links come with their safety check.

use super::highlight::{highlight, HlSeg};
use super::link_safety::{masked_link_check, MaskedLinkCheck};
use super::markdown::{close_dangling_fence, is_plain_parse, parse_message, Block, Inline, LinkKind, ListBlock, SizeTag};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    /// Every spoiler around this run (hidden until each is revealed).
    pub spoilers: Vec<u32>,
    pub size: Option<SizeTag>,
    /// The masked link this run is part of (0: none). Text inside a label is never linkified.
    pub link: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RKind {
    Para { pad: bool },
    Heading { level: u8 },
    Subtext,
    Item { ordered: bool, number: u64, depth: u32 },
    Code { lang: Option<String>, code: String, segs: Vec<HlSeg>, clipped: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RBlock { pub kind: RKind, pub runs: Vec<RRun>, pub quote: u32 }

#[derive(Debug, Clone, PartialEq)]
pub struct RLink { pub id: u32, pub url: String, pub label: String, pub check: MaskedLinkCheck }

#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    /// Nothing to format: draw `plain_text` exactly as an unformatted message always was.
    pub plain: bool,
    /// The text with escapes resolved (`2 \* 3` → `2 * 3`), for the plain case.
    pub plain_text: String,
    pub blocks: Vec<RBlock>,
    pub links: Vec<RLink>,
    pub spoiler_count: u32,
}

#[derive(Default, Clone)]
struct St { bold: bool, italic: bool, underline: bool, strike: bool, spoilers: Vec<u32>, size: Option<SizeTag>, link: u32 }

struct Cx { links: Vec<RLink>, spoilers: u32, quote: u32, quote_seq: u32, out: Vec<RBlock> }

fn nodes_text(nodes: &[Inline]) -> String {
    let mut s = String::new();
    for n in nodes {
        match n {
            Inline::Text(v) | Inline::Code(v) => s.push_str(v),
            Inline::CodeBlock { v, .. } => s.push_str(v),
            Inline::Link { c, .. } | Inline::Strong(c) | Inline::Em(c) | Inline::U(c) | Inline::Strike(c) | Inline::Spoiler(c) | Inline::Size { c, .. } => s.push_str(&nodes_text(c)),
        }
    }
    s
}

fn code_text(raw: &str) -> String { crate::text::mentions_to_display(raw) }

/// Inline nodes into runs; a code block met inside a paragraph closes the current block and
/// becomes its own (desktop draws it as a block on screen).
fn inline(nodes: &[Inline], st: &St, cx: &mut Cx, runs: &mut Vec<RRun>, kind_after: &RKind) {
    for n in nodes {
        let mut s = st.clone();
        match n {
            Inline::Text(v) => runs.push(run(v.clone(), st, false)),
            Inline::Code(v) => runs.push(run(code_text(v), st, true)),
            Inline::CodeBlock { lang, v, clipped } => {
                let prev = std::mem::take(runs);
                if !prev.is_empty() { cx.out.push(RBlock { kind: kind_after.clone(), runs: prev, quote: cx.quote }); }
                let code = code_text(v);
                let segs = highlight(&code, lang.as_deref());
                cx.out.push(RBlock { kind: RKind::Code { lang: lang.clone(), code, segs, clipped: *clipped }, runs: vec![], quote: cx.quote });
            }
            Inline::Strong(c) => { s.bold = true; inline(c, &s, cx, runs, kind_after) }
            Inline::Em(c) => { s.italic = true; inline(c, &s, cx, runs, kind_after) }
            Inline::U(c) => { s.underline = true; inline(c, &s, cx, runs, kind_after) }
            Inline::Strike(c) => { s.strike = true; inline(c, &s, cx, runs, kind_after) }
            Inline::Spoiler(c) => { cx.spoilers += 1; s.spoilers.push(cx.spoilers); inline(c, &s, cx, runs, kind_after) }
            Inline::Size { size, c } => { s.size = Some(*size); inline(c, &s, cx, runs, kind_after) }
            Inline::Link { url, kind, c } => {
                if *kind == LinkKind::Angle || st.link != 0 { runs.push(run(url.clone(), st, false)); continue; }
                let id = cx.links.len() as u32 + 1;
                let label = nodes_text(c);
                cx.links.push(RLink { id, url: url.clone(), check: masked_link_check(&label, url), label });
                s.link = id;
                inline(c, &s, cx, runs, kind_after);
            }
        }
    }
}

fn run(text: String, st: &St, code: bool) -> RRun {
    RRun { text, bold: st.bold, italic: st.italic, underline: st.underline, strike: st.strike, code, spoilers: st.spoilers.clone(), size: st.size, link: st.link }
}

fn emit(cx: &mut Cx, kind: RKind, nodes: &[Inline]) {
    let before = cx.out.len();
    let mut runs = Vec::new();
    // Text before a code block that splits a paragraph is a plain paragraph (the pad belongs to the end).
    let after = match &kind { RKind::Para { .. } => RKind::Para { pad: false }, k => k.clone() };
    inline(nodes, &St::default(), cx, &mut runs, &after);
    let split = cx.out.len() > before;
    if !runs.is_empty() || !split {
        cx.out.push(RBlock { kind, runs, quote: cx.quote });
    } else if let RKind::Para { pad: true } = kind {
        // A blank line after a trailing code block still shows.
        cx.out.push(RBlock { kind, runs, quote: cx.quote });
    }
}

fn list(cx: &mut Cx, l: &ListBlock, depth: u32) {
    for (i, it) in l.items.iter().enumerate() {
        emit(cx, RKind::Item { ordered: l.ordered, number: l.start + i as u64, depth }, &it.c);
        if let Some(sub) = &it.sub { list(cx, sub, depth + 1); }
    }
}

fn blocks(cx: &mut Cx, bs: &[Block]) {
    for b in bs {
        match b {
            Block::Para { c, pad } => emit(cx, RKind::Para { pad: *pad }, c),
            Block::Heading { level, c } => emit(cx, RKind::Heading { level: *level }, c),
            Block::Subtext { c } => emit(cx, RKind::Subtext, c),
            Block::List(l) => list(cx, l, 0),
            Block::Quote { c } => {
                let saved = cx.quote;
                cx.quote_seq += 1;
                cx.quote = cx.quote_seq;
                blocks(cx, c);
                cx.quote = saved;
            }
        }
    }
}

/// Desktop `renderFormatted` as data. `truncated`: a cut-down preview (close a dangling fence).
pub fn render(text: &str, truncated: bool) -> Rendered {
    let src = if truncated { close_dangling_fence(text) } else { text.to_owned() };
    let parsed = parse_message(&src);
    if parsed.is_empty() {
        return Rendered { plain: true, plain_text: text.to_owned(), blocks: vec![], links: vec![], spoiler_count: 0 };
    }
    if is_plain_parse(&parsed) {
        let Block::Para { c, .. } = &parsed[0] else { unreachable!() };
        return Rendered { plain: true, plain_text: nodes_text(c), blocks: vec![], links: vec![], spoiler_count: 0 };
    }
    let mut cx = Cx { links: vec![], spoilers: 0, quote: 0, quote_seq: 0, out: vec![] };
    blocks(&mut cx, &parsed);
    Rendered { plain: false, plain_text: String::new(), blocks: cx.out, links: cx.links, spoiler_count: cx.spoilers }
}
