//! What the phone SENDS: the composer holds message markup, and before sending it is re-written
//! the way desktop's WYSIWYG composer writes the same formatting (desktop `richWire.ts`
//! `wireFromDoc` + `extractUniformSize`): the markup is read into desktop's document model
//! (lines of runs with style marks), canonicalised, serialised with desktop's delimiter order
//! (`STACK_MARKS`, longest-running mark outermost), and CHECKED by parsing the result back. When
//! the check fails (a literal `*` typed on purpose, an escape) the person's own markup goes
//! unchanged — it already renders as they saw it. So the bytes match desktop's for the same
//! formatting, and the meaning never changes.

use super::markdown::{parse_message, utf16, string, Block, Inline, LinkKind, ListBlock, SizeTag};

pub const M_B: u8 = 1;
pub const M_I: u8 = 2;
pub const M_U: u8 = 4;
pub const M_S: u8 = 8;
pub const M_SP: u8 = 16;
pub const M_C: u8 = 32;
pub const M_SM: u8 = 64;
pub const M_LG: u8 = 128;
const SIZE_MARKS: u8 = M_SM | M_LG;
const MAX_LIST_INDENT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BType { P, H1, H2, H3, Sub, Ul, Ol, Code }
impl BType { fn is_list(self) -> bool { matches!(self, BType::Ul | BType::Ol) } fn is_heading(self) -> bool { matches!(self, BType::H1 | BType::H2 | BType::H3) } }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run { pub t: Vec<u16>, pub m: u8 }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DBlock { pub ty: BType, pub q: bool, pub ind: usize, pub num: u64, pub lang: Option<String>, pub runs: Vec<Run> }

fn mk(ty: BType, runs: Vec<Run>, q: bool) -> DBlock { DBlock { ty, q, ind: 0, num: 1, lang: None, runs } }
fn block_text(b: &DBlock) -> Vec<u16> { b.runs.iter().flat_map(|r| r.t.iter().copied()).collect() }
fn block_len(b: &DBlock) -> usize { b.runs.iter().map(|r| r.t.len()).sum() }

fn norm_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for r in runs {
        if r.t.is_empty() { continue; }
        match out.last_mut() { Some(l) if l.m == r.m => l.t.extend(r.t), _ => out.push(r) }
    }
    out
}

fn slice_runs(runs: &[Run], a: usize, b: usize) -> Vec<Run> {
    let mut out = Vec::new();
    let mut at = 0;
    for r in runs {
        let (s, e) = (at, at + r.t.len());
        at = e;
        if e <= a || s >= b { continue; }
        out.push(Run { t: r.t[a.saturating_sub(s)..(b - s).min(r.t.len())].to_vec(), m: r.m });
    }
    out
}

// ── markup -> doc (desktop docFromWire) ─────────────────────────────────────

fn inline_runs(n: &Inline, m: u8, out: &mut Vec<Run>, split: Option<&mut dyn FnMut(DBlock, &mut Vec<Run>)>) {
    match n {
        Inline::Text(v) => out.push(Run { t: utf16(v), m }),
        Inline::Code(v) => out.push(Run { t: utf16(v), m: m | M_C }),
        Inline::CodeBlock { lang, v, .. } => match split {
            Some(f) => { let mut b = mk(BType::Code, if v.is_empty() { vec![] } else { vec![Run { t: utf16(v), m: 0 }] }, false); b.lang = lang.clone(); f(b, out) }
            None => out.push(Run { t: utf16(&v.replace('\n', " ")), m: m | M_C }),
        },
        Inline::Link { url, kind, c } => {
            if *kind == LinkKind::Angle { out.push(Run { t: utf16(&format!("<{url}>")), m }); return; }
            out.push(Run { t: utf16("["), m });
            for x in c { inline_runs(x, m, out, None); }
            out.push(Run { t: utf16(&format!("]({url})")), m });
        }
        Inline::Size { size, c } => {
            let bit = if *size == SizeTag::Small { M_SM } else { M_LG };
            let mm = (m & !SIZE_MARKS) | bit;
            match split { Some(f) => for x in c { inline_runs(x, mm, out, Some(&mut *f)) }, None => for x in c { inline_runs(x, mm, out, None) } }
        }
        Inline::Strong(c) | Inline::Em(c) | Inline::U(c) | Inline::Strike(c) | Inline::Spoiler(c) => {
            let bit = match n { Inline::Strong(_) => M_B, Inline::Em(_) => M_I, Inline::U(_) => M_U, Inline::Strike(_) => M_S, _ => M_SP };
            match split { Some(f) => for x in c { inline_runs(x, m | bit, out, Some(&mut *f)) }, None => for x in c { inline_runs(x, m | bit, out, None) } }
        }
    }
}

fn para_blocks(nodes: &[Inline], q: bool, out: &mut Vec<DBlock>) {
    let start_len = out.len();
    let mut runs: Vec<Run> = Vec::new();
    let mut ends_in_code = false;
    let mut pending: Vec<DBlock> = Vec::new();
    for n in nodes {
        ends_in_code = false;
        let mut split_hit = false;
        {
            let mut f = |code: DBlock, runs_now: &mut Vec<Run>| {
                if !runs_now.is_empty() { pending.push(mk(BType::P, std::mem::take(runs_now), q)); }
                pending.push(code);
                split_hit = true;
            };
            inline_runs(n, 0, &mut runs, Some(&mut f));
        }
        if split_hit { out.append(&mut pending); ends_in_code = true; }
        if !runs.is_empty() { ends_in_code = false; }
    }
    if !runs.is_empty() || out.len() == start_len || !ends_in_code { out.push(mk(BType::P, runs, q)); }
}

fn list_blocks(list: &ListBlock, depth: usize, q: bool, out: &mut Vec<DBlock>) {
    for (i, item) in list.items.iter().enumerate() {
        let mut runs = Vec::new();
        for n in &item.c { inline_runs(n, 0, &mut runs, None); }
        let mut b = mk(if list.ordered { BType::Ol } else { BType::Ul }, runs, q);
        b.ind = depth;
        b.num = list.start + i as u64;
        out.push(b);
        if let Some(sub) = &item.sub { list_blocks(sub, depth + 1, q, out); }
    }
}

fn blocks_from_tree(nodes: &[Block], q: bool, out: &mut Vec<DBlock>) {
    for node in nodes {
        match node {
            Block::Para { c, .. } => para_blocks(c, q, out),
            Block::Heading { level, c } => {
                let mut runs = Vec::new();
                for n in c { inline_runs(n, 0, &mut runs, None); }
                out.push(mk(match level { 1 => BType::H1, 2 => BType::H2, _ => BType::H3 }, runs, q));
            }
            Block::Subtext { c } => {
                let mut runs = Vec::new();
                for n in c { inline_runs(n, 0, &mut runs, None); }
                out.push(mk(BType::Sub, runs, q));
            }
            Block::Quote { c } => if c.is_empty() { out.push(mk(BType::P, vec![], true)) } else { blocks_from_tree(c, true, out) },
            Block::List(l) => list_blocks(l, 0, q, out),
        }
    }
}

fn lang_ok(l: &str) -> bool { (1..=32).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-.#".contains(&b)) }

/// Desktop `normalizeDoc` (the parts a parsed document can need).
fn normalize(doc: Vec<DBlock>) -> Vec<DBlock> {
    let mut out: Vec<DBlock> = Vec::new();
    for mut b in doc {
        if b.ty == BType::Code {
            let t = block_text(&b);
            let runs_ok = if t.is_empty() { b.runs.is_empty() } else { b.runs.len() == 1 && b.runs[0].m == 0 };
            let lok = b.lang.as_deref().is_none_or(lang_ok);
            if !runs_ok || b.ind != 0 || !lok || b.q {
                b.q = false; b.ind = 0;
                if !lok { b.lang = None; }
                if !runs_ok { b.runs = if t.is_empty() { vec![] } else { vec![Run { t, m: 0 }] }; }
            }
        } else {
            b.runs = norm_runs(b.runs);
            if !b.ty.is_list() { b.ind = 0; }
            b.lang = None;
            if b.runs.iter().any(|r| r.t.contains(&0x0a)) {
                let text = block_text(&b);
                let mut at = 0;
                let mut first = true;
                for line in text.split(|&c| c == 0x0a) {
                    let lr = slice_runs(&b.runs, at, at + line.len());
                    at += line.len() + 1;
                    let ty = if first || b.ty.is_list() { b.ty } else { BType::P };
                    out.push(DBlock { ty, ind: if ty.is_list() { b.ind } else { 0 }, runs: norm_runs(lr), ..b.clone() });
                    first = false;
                }
                continue;
            }
        }
        out.push(b);
    }
    if out.is_empty() { out.push(mk(BType::P, vec![], false)); }
    let mut heads: Vec<BType> = Vec::new();
    let mut counters: Vec<u64> = Vec::new();
    for i in 0..out.len() {
        if !out[i].ty.is_list() { heads.clear(); counters.clear(); continue; }
        let in_list = i > 0 && out[i - 1].ty.is_list() && out[i - 1].q == out[i].q;
        if !in_list { heads.clear(); counters.clear(); }
        let max_ind = if in_list { (out[i - 1].ind + 1).min(MAX_LIST_INDENT) } else { 0 };
        let b = &out[i];
        let ind = b.ind.min(max_ind);
        heads.truncate(ind + 1);
        counters.truncate(ind + 1);
        let mut ty = b.ty;
        let start_num = if ty == BType::Ol { b.num.min(999_999_999) } else { 1 };
        let mut num;
        if let Some(&h) = heads.get(ind) {
            if ind > 0 { ty = h; }
            if ty == h { num = counters[ind] + 1; } else { heads = vec![ty]; counters.clear(); num = start_num; }
        } else {
            while heads.len() < ind { heads.push(ty); counters.push(0); }
            heads.push(ty);
            num = start_num;
        }
        if counters.len() <= ind { counters.resize(ind + 1, 0); }
        counters[ind] = num;
        if ty == BType::Ul { num = 1; }
        let b = &mut out[i];
        b.ind = ind; b.ty = ty; b.num = num;
    }
    out
}

pub fn doc_from_wire(text: &str) -> Vec<DBlock> {
    if text.is_empty() { return vec![mk(BType::P, vec![], false)]; }
    let mut out = Vec::new();
    blocks_from_tree(&parse_message(text), false, &mut out);
    normalize(out)
}

// ── doc -> markup (desktop wireFromDoc, DEFAULT_OPTS) ───────────────────────

fn ws(c: u16) -> bool { super::markdown::js_space(c) }

fn trim_edge_marks(runs: Vec<Run>) -> Vec<Run> {
    let edge = |r: &Run| r.m & (M_B | M_I | M_U | M_S) != 0 && (r.t.first().is_some_and(|&c| ws(c)) || r.t.last().is_some_and(|&c| ws(c)));
    if !runs.iter().any(edge) { return runs; }
    let text: Vec<u16> = runs.iter().flat_map(|r| r.t.iter().copied()).collect();
    let mut marks: Vec<u8> = runs.iter().flat_map(|r| std::iter::repeat_n(r.m, r.t.len())).collect();
    for bit in [M_B, M_I, M_U, M_S] {
        let mut k = 0;
        while k < text.len() {
            if marks[k] & bit == 0 { k += 1; continue; }
            let mut e = k;
            while e < text.len() && marks[e] & bit != 0 { e += 1; }
            let mut s = k;
            while s < e && ws(text[s]) { marks[s] &= !bit; s += 1; }
            let mut t = e;
            while t > s && ws(text[t - 1]) { marks[t - 1] &= !bit; t -= 1; }
            k = e;
        }
    }
    let mut out: Vec<Run> = Vec::new();
    for (k, &c) in text.iter().enumerate() {
        match out.last_mut() { Some(l) if l.m == marks[k] => l.t.push(c), _ => out.push(Run { t: vec![c], m: marks[k] }) }
    }
    out
}

fn trim_leading(mut runs: Vec<Run>) -> Vec<Run> {
    while let Some(first) = runs.first_mut() {
        let k = first.t.iter().take_while(|&&c| ws(c)).count();
        if k == 0 { break; }
        if k < first.t.len() { first.t.drain(..k); break; }
        runs.remove(0);
    }
    runs
}

pub fn canonical_doc(doc: Vec<DBlock>) -> Vec<DBlock> {
    let out = doc.into_iter().map(|mut b| {
        if b.ty == BType::Code {
            let t = block_text(&b);
            let s = t.iter().take_while(|&&c| c == 0x0a).count();
            let e = t.len() - t[s..].iter().rev().take_while(|&&c| c == 0x0a).count();
            let tr = t[s..e.max(s)].to_vec();
            b.runs = if tr.is_empty() { vec![] } else { vec![Run { t: tr, m: 0 }] };
            return b;
        }
        let mut runs = trim_edge_marks(b.runs);
        if b.ty.is_heading() || b.ty.is_list() || b.ty == BType::Sub { runs = trim_leading(runs); }
        b.runs = norm_runs(runs);
        b
    }).collect();
    normalize(out)
}

/// Outermost first: a size span wraps the other styles.
const STACK: [u8; 7] = [M_LG, M_SM, M_SP, M_S, M_U, M_B, M_I];

fn delim(mk: u8, close: bool) -> &'static str {
    match (mk, close) {
        (M_SM, false) => "[small]", (M_SM, true) => "[/small]",
        (M_LG, false) => "[large]", (M_LG, true) => "[/large]",
        (M_B, _) => "**", (M_I, _) => "*", (M_U, _) => "__", (M_S, _) => "~~", _ => "||",
    }
}

fn code_span(t: &[u16]) -> Vec<u16> {
    let mut lens = std::collections::HashSet::new();
    let mut i = 0;
    while i < t.len() { if t[i] == b'`' as u16 { let s = i; while i < t.len() && t[i] == b'`' as u16 { i += 1; } lens.insert(i - s); } else { i += 1; } }
    let fence = if !lens.contains(&1) { utf16("`") } else { utf16("``") };
    let tick = b'`' as u16;
    let pad = t.first() == Some(&tick) || t.last() == Some(&tick) || (t.len() >= 2 && t[0] == 0x20 && t[t.len() - 1] == 0x20 && !t.iter().all(|&c| ws(c)));
    let mut out = fence.clone();
    if pad { out.push(0x20); }
    out.extend_from_slice(t);
    if pad { out.push(0x20); }
    out.extend(fence);
    out
}

fn inline_wire(runs: &[Run]) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::new();
    let mut stack: Vec<u8> = Vec::new();
    let extent = |k: usize, bit: u8| -> usize { runs[k..].iter().take_while(|r| r.m & bit != 0).map(|r| r.t.len()).sum() };
    for (k, r) in runs.iter().enumerate() {
        let want = r.m;
        let j = stack.iter().position(|&mk| want & mk == 0).unwrap_or(stack.len());
        for t in (j..stack.len()).rev() { out.extend(utf16(delim(stack[t], true))); }
        stack.truncate(j);
        let mut open: Vec<u8> = STACK.iter().copied().filter(|&mk| want & mk != 0 && !stack.contains(&mk)).collect();
        open.sort_by(|&x, &y| extent(k, y).cmp(&extent(k, x)).then(STACK.iter().position(|&s| s == x).cmp(&STACK.iter().position(|&s| s == y))));
        for mk in open { out.extend(utf16(delim(mk, false))); stack.push(mk); }
        if want & M_C != 0 { out.extend(code_span(&r.t)); } else { out.extend_from_slice(&r.t); }
    }
    for t in (0..stack.len()).rev() { out.extend(utf16(delim(stack[t], true))); }
    out
}

fn escape_line_start(line: Vec<u16>) -> Vec<u16> {
    let s = string(&line);
    let mut h = 0;
    while h < line.len() && line[h] == b'#' as u16 { h += 1; }
    if (1..=3).contains(&h) {
        let rest = &line[h..];
        let k = rest.iter().take_while(|&&c| c == 0x20 || c == 0x09).count();
        let content_follows = k > 0 && k < rest.len() && !ws(rest[k]);
        let only_ws = k == rest.len();
        if content_follows || (only_ws && s.ends_with(' ')) { let mut o = utf16("\\"); o.extend(line); return o; }
    }
    if s.starts_with("-#") {
        let rest = &line[2..];
        let k = rest.iter().take_while(|&&c| c == 0x20 || c == 0x09).count();
        if k > 0 && (k == rest.len() || !ws(rest[k])) { let mut o = utf16("\\"); o.extend(line); return o; }
    }
    if s.starts_with("> ") || s.starts_with(">>> ") || s == ">>>" { let mut o = utf16("\\"); o.extend(line); return o; }
    let ind = line.iter().take_while(|&&c| c == 0x20 || c == 0x09).count();
    let body = &line[ind..];
    if !body.is_empty() && (body[0] == b'-' as u16 || body[0] == b'*' as u16) && body.get(1).is_some_and(|&c| c == 0x20 || c == 0x09) {
        let mut o = line[..ind].to_vec(); o.push(b'\\' as u16); o.extend_from_slice(body); return o;
    }
    let d = body.iter().take_while(|&&c| (0x30..=0x39).contains(&c)).count();
    if (1..=9).contains(&d) && body.get(d) == Some(&(b'.' as u16)) && body.get(d + 1).is_some_and(|&c| c == 0x20 || c == 0x09) {
        let mut o = line[..ind + d].to_vec(); o.extend(utf16("\\.")); o.extend_from_slice(&body[d + 1..]); return o;
    }
    line
}

fn block_wire(b: &DBlock) -> Vec<u16> {
    let qp = if b.q { "> " } else { "" };
    if b.ty == BType::Code {
        let t = block_text(b);
        let lang = b.lang.clone().unwrap_or_default();
        let mut lines: Vec<Vec<u16>> = vec![utf16(&format!("```{lang}"))];
        if !t.is_empty() { for l in t.split(|&c| c == 0x0a) { lines.push(l.to_vec()); } }
        lines.push(utf16("```"));
        let mut out = Vec::new();
        for (i, l) in lines.into_iter().enumerate() { if i > 0 { out.push(0x0a); } out.extend(utf16(qp)); out.extend(l); }
        return out;
    }
    let body = inline_wire(&b.runs);
    let mut out = utf16(qp);
    match b.ty {
        BType::H1 | BType::H2 | BType::H3 => { out.extend(utf16(&"#".repeat(match b.ty { BType::H1 => 1, BType::H2 => 2, _ => 3 }))); out.push(0x20); out.extend(body); }
        BType::Sub => { out.extend(utf16("-# ")); out.extend(body); }
        BType::Ul => { out.extend(utf16(&"  ".repeat(b.ind))); out.extend(utf16("- ")); out.extend(body); }
        BType::Ol => { out.extend(utf16(&"  ".repeat(b.ind))); out.extend(utf16(&format!("{}. ", b.num))); out.extend(body); }
        _ => {
            if block_len(b) == 0 { return if b.q { utf16("> ") } else { vec![] }; }
            out.extend(escape_line_start(body));
        }
    }
    out
}

fn join_wire(doc: &[DBlock]) -> String {
    let mut s: Vec<u16> = Vec::new();
    for (i, b) in doc.iter().enumerate() { if i > 0 { s.push(0x0a); } s.extend(block_wire(b)); }
    string(&s)
}

/// Desktop's composer output for this document, when the plain serialisation parses back to it.
fn wire_from_doc(doc: Vec<DBlock>) -> Option<String> {
    let doc = canonical_doc(doc);
    let text = join_wire(&doc);
    (canonical_doc(doc_from_wire(&text)) == doc).then_some(text)
}

/// The markup the phone sends for what the person composed (see the module doc).
pub fn canonical_wire(markup: &str) -> String {
    if !markup.encode_utf16().any(|c| matches!(c, 0x2a | 0x5f | 0x7e | 0x7c | 0x60 | 0x5c | 0x5b | 0x3c | 0x23 | 0x3e | 0x2d) || (0x30..=0x39).contains(&c)) {
        return markup.to_owned();
    }
    let doc = doc_from_wire(markup);
    match wire_from_doc(doc.clone()) {
        Some(w) if canonical_doc(doc) == canonical_doc(doc_from_wire(&w)) => w,
        _ => markup.to_owned(),
    }
}

/// Desktop `extractUniformSize`: when EVERY character has the same span size, the message goes as
/// the per-message `size` field with clean text (what older clients render best).
pub fn extract_uniform_size(wire: &str) -> (String, Option<SizeTag>) {
    if !wire.contains("[small]") && !wire.contains("[large]") { return (wire.to_owned(), None); }
    let doc = doc_from_wire(wire);
    let mut seen: Option<Option<SizeTag>> = None;
    for b in &doc {
        for r in &b.runs {
            if r.t.iter().all(|&c| ws(c)) { continue; }
            let sz = if b.ty == BType::Code { None } else if r.m & M_LG != 0 { Some(SizeTag::Large) } else if r.m & M_SM != 0 { Some(SizeTag::Small) } else { None };
            match seen { None => seen = Some(sz), Some(s) if s != sz => return (wire.to_owned(), None), _ => {} }
        }
    }
    let Some(Some(size)) = seen else { return (wire.to_owned(), None) };
    let cleared: Vec<DBlock> = doc.into_iter().map(|mut b| { for r in &mut b.runs { r.m &= !SIZE_MARKS; } b.runs = norm_runs(b.runs); b }).collect();
    match wire_from_doc(cleared) { Some(t) => (t, Some(size)), None => (wire.to_owned(), None) }
}

/// What the composer sends: canonical markup, then a uniform size moved to the message field.
pub fn outgoing(markup: &str) -> (String, Option<SizeTag>) {
    extract_uniform_size(&canonical_wire(markup))
}
