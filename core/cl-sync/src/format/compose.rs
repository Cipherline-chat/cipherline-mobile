//! The phone composer's formatting edits: desktop `utils/formatting/composerFormat.ts` ported unit
//! for unit (UTF-16 offsets, JavaScript `\s`), plus the size spans desktop's WYSIWYG box applies
//! (`[small]` / `[large]`), what is "on" at the caret (pressed buttons), and the styling of the
//! composer's own text.
//!
//! Every function takes the field's text and selection and returns the new text and selection.

use super::markdown::{js_space, parse_with_spans, SrcStyle};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit { pub value: String, pub sel_start: usize, pub sel_end: usize }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action { Bold, Italic, Underline, Strike, Code, Spoiler, Quote, Bullet, Number, Heading, CodeBlock, Link }

impl Action {
    pub fn from_id(s: &str) -> Option<Action> {
        Some(match s {
            "bold" => Action::Bold, "italic" => Action::Italic, "underline" => Action::Underline, "strike" => Action::Strike,
            "code" => Action::Code, "spoiler" => Action::Spoiler, "quote" => Action::Quote, "bullet" => Action::Bullet,
            "number" => Action::Number, "heading" => Action::Heading, "codeBlock" => Action::CodeBlock, "link" => Action::Link,
            _ => return None,
        })
    }
    fn marker(self) -> &'static str {
        match self { Action::Bold => "**", Action::Italic => "*", Action::Underline => "__", Action::Strike => "~~", Action::Code => "`", _ => "||" }
    }
}

type U = Vec<u16>;
fn u(s: &str) -> U { s.encode_utf16().collect() }
fn s_(v: &[u16]) -> String { String::from_utf16_lossy(v) }
fn cat(parts: &[&[u16]]) -> U { let mut o = Vec::new(); for p in parts { o.extend_from_slice(p); } o }
fn edit(v: U, a: usize, b: usize) -> Edit { Edit { value: s_(&v), sel_start: a, sel_end: b } }
fn trim_js(v: &[u16]) -> &[u16] {
    let s = v.iter().take_while(|&&c| js_space(c)).count();
    let e = v.len() - v[s..].iter().rev().take_while(|&&c| js_space(c)).count();
    &v[s..e]
}
fn find(v: &[u16], c: u16, from: usize) -> Option<usize> { v.get(from..)?.iter().position(|&x| x == c).map(|p| p + from) }
/// JavaScript `lastIndexOf('\n', from)` (a negative `from` searches position 0 only).
fn last_nl(v: &[u16], from: isize) -> isize {
    let f = from.max(0) as usize;
    if v.is_empty() { return -1; }
    let f = f.min(v.len() - 1);
    (0..=f).rev().find(|&i| v[i] == 0x0a).map(|i| i as isize).unwrap_or(-1)
}

fn run_left(s: &[u16], end: usize, ch: u16) -> usize { let mut n = 0; while end >= n + 1 && s[end - n - 1] == ch { n += 1; } n }
fn run_right(s: &[u16], start: usize, ch: u16) -> usize { let mut n = 0; while start + n < s.len() && s[start + n] == ch { n += 1; } n }

fn run_has(a: Action, run: usize) -> bool {
    match a { Action::Italic => run % 2 == 1, Action::Bold => run >= 2, _ => run >= a.marker().len() }
}

/// Toggle an inline style around the selection (desktop `toggleInline`).
pub fn toggle_inline(value: &str, sel_start: usize, sel_end: usize, a: Action) -> Edit {
    let v = u(value);
    let marker = u(a.marker());
    let ch = marker[0];
    let m = marker.len();
    let mut s = sel_start.min(sel_end).min(v.len());
    let mut e = sel_start.max(sel_end).min(v.len());
    while s < e && js_space(v[s]) { s += 1; }
    while e > s && js_space(v[e - 1]) { e -= 1; }
    let left = run_left(&v, s, ch);
    let right = run_right(&v, e, ch);
    if run_has(a, left) && run_has(a, right) {
        return edit(cat(&[&v[..s - m], &v[s..e], &v[e + m..]]), s - m, e - m);
    }
    if e - s >= 2 * m + 1 {
        let in_left = run_right(&v, s, ch);
        let in_right = run_left(&v, e, ch);
        if in_left == in_right && run_has(a, in_left) && e - s > in_left * 2 {
            let inner = &v[s + m..e - m];
            return edit(cat(&[&v[..s], inner, &v[e..]]), s, s + inner.len());
        }
    }
    if s >= e {
        let at = sel_start.min(sel_end).min(v.len());
        return edit(cat(&[&v[..at], &marker, &marker, &v[at..]]), at + m, at + m);
    }
    if a == Action::Code && v[s..e].contains(&0x0a) { return toggle_code_block(value, s, e); }
    edit(cat(&[&v[..s], &marker, &v[s..e], &marker, &v[e..]]), s + m, e + m)
}

/// Wrap the selection in a ``` block on its own lines, or unwrap one.
pub fn toggle_code_block(value: &str, sel_start: usize, sel_end: usize) -> Edit {
    let v = u(value);
    let s = sel_start.min(sel_end).min(v.len());
    let e = sel_start.max(sel_end).min(v.len());
    let sel = &v[s..e];
    let fence = u("```");
    if sel.len() >= 6 && sel.starts_with(&fence) && sel.ends_with(&fence) {
        if let Some(nl) = find(sel, 0x0a, 0) {
            if nl + 1 <= sel.len() - 3 {
                let mut inner = &sel[nl + 1..sel.len() - 3];
                if inner.last() == Some(&0x0a) { inner = &inner[..inner.len() - 1]; }
                let inner = inner.to_vec();
                return edit(cat(&[&v[..s], &inner, &v[e..]]), s, s + inner.len());
            }
        }
    }
    let before = &v[..s];
    let after = &v[e..];
    let lead = if before.is_empty() || before.last() == Some(&0x0a) { u("") } else { u("\n") };
    let trail = if after.is_empty() || after.first() == Some(&0x0a) { u("") } else { u("\n") };
    let open = cat(&[&lead, &u("```\n")]);
    let close = cat(&[&u("\n```"), &trail]);
    let inner_start = s + open.len();
    edit(cat(&[before, &open, sel, &close, after]), inner_start, inner_start + sel.len())
}

fn urlish(v: &[u16]) -> bool {
    let s = s_(v).to_lowercase();
    (s.starts_with("http://") && s.len() > 7 || s.starts_with("https://") && s.len() > 8 || s.starts_with("www.") && s.len() > 4)
        && !v.iter().any(|&c| js_space(c))
}

/// `[selection](https://)` with the URL placeholder selected; a selected URL becomes the destination.
pub fn insert_link(value: &str, sel_start: usize, sel_end: usize) -> Edit {
    let v = u(value);
    let s = sel_start.min(sel_end).min(v.len());
    let e = sel_start.max(sel_end).min(v.len());
    let sel = trim_js(&v[s..e]).to_vec();
    if !sel.is_empty() && urlish(&sel) {
        let url = if s_(&sel).to_lowercase().starts_with("www.") { cat(&[&u("https://"), &sel]) } else { sel.clone() };
        let label = u("link text");
        let ins = cat(&[&u("["), &label, &u("]("), &url, &u(")")]);
        return edit(cat(&[&v[..s], &ins, &v[e..]]), s + 1, s + 1 + label.len());
    }
    let label = if sel.is_empty() { u("link text") } else { sel.clone() };
    let ins = cat(&[&u("["), &label, &u("](https://)")]);
    let url_start = s + label.len() + 3;
    if sel.is_empty() { return edit(cat(&[&v[..s], &ins, &v[e..]]), s + 1, s + 1 + label.len()); }
    edit(cat(&[&v[..s], &ins, &v[e..]]), url_start, url_start + 8)
}

/// `^(\s*)` length.
fn lead_ws(l: &[u16]) -> usize { l.iter().take_while(|&&c| js_space(c)).count() }
/// `^(\s*)[-*] ` → indent length.
fn bullet_re(l: &[u16]) -> Option<usize> {
    let i = lead_ws(l);
    (l.get(i).is_some_and(|&c| c == b'-' as u16 || c == b'*' as u16) && l.get(i + 1) == Some(&0x20)).then_some(i)
}
/// `^(\s*)\d{1,9}\. ` → (indent, digits).
fn number_re(l: &[u16]) -> Option<(usize, usize)> {
    let i = lead_ws(l);
    let d = l[i..].iter().take_while(|&&c| (0x30..=0x39).contains(&c)).count();
    ((1..=9).contains(&d) && l.get(i + d) == Some(&(b'.' as u16)) && l.get(i + d + 1) == Some(&0x20)).then_some((i, d))
}
/// `^> ?` → its length.
fn quote_re(l: &[u16]) -> Option<usize> { (l.first() == Some(&(b'>' as u16))).then(|| if l.get(1) == Some(&0x20) { 2 } else { 1 }) }
/// `^(#{1,3}) ` → level.
fn heading_re(l: &[u16]) -> Option<usize> {
    let h = l.iter().take_while(|&&c| c == b'#' as u16).count().min(3);
    // `#{1,3}` then a space: with more than three #, the fourth is not a space.
    (h >= 1 && l.get(h) == Some(&0x20)).then_some(h)
}

fn line_bounds(v: &[u16], s: usize, e: usize) -> (usize, usize) {
    let from = (last_nl(v, s as isize - 1) + 1) as usize;
    let end_at = if e > s && v[e - 1] == 0x0a { e - 1 } else { e };
    let to = find(v, 0x0a, end_at).unwrap_or(v.len());
    (from, to)
}

/// Toggle a line prefix on every line the selection touches; heading cycles # → ## → ### → none.
pub fn toggle_line_prefix(value: &str, sel_start: usize, sel_end: usize, a: Action) -> Edit {
    let v = u(value);
    let s = sel_start.min(sel_end).min(v.len());
    let e = sel_start.max(sel_end).min(v.len());
    let (from, to) = line_bounds(&v, s, e);
    let from = from.min(to);
    let lines: Vec<&[u16]> = v[from..to].split(|&c| c == 0x0a).collect();
    let out: Vec<U> = if a == Action::Heading {
        let level = heading_re(lines[0]).unwrap_or(0);
        let next = if level >= 3 { 0 } else { level + 1 };
        lines.iter().map(|l| {
            let bare: &[u16] = match heading_re(l) { Some(h) => &l[h + 1..], None => l };
            if next == 0 { bare.to_vec() } else { cat(&[&u(&"#".repeat(next)), &u(" "), bare]) }
        }).collect()
    } else {
        let has = |l: &[u16]| match a { Action::Quote => quote_re(l).is_some(), Action::Bullet => bullet_re(l).is_some(), _ => number_re(l).is_some() };
        let non_empty: Vec<&&[u16]> = lines.iter().filter(|l| !trim_js(l).is_empty()).collect();
        let all_have = !non_empty.is_empty() && non_empty.iter().all(|l| has(l));
        if all_have {
            lines.iter().map(|l| match a {
                Action::Quote => match quote_re(l) { Some(k) => l[k..].to_vec(), None => l.to_vec() },
                Action::Bullet => match bullet_re(l) { Some(i) => cat(&[&l[..i], &l[i + 2..]]), None => l.to_vec() },
                _ => match number_re(l) { Some((i, d)) => cat(&[&l[..i], &l[i + d + 2..]]), None => l.to_vec() },
            }).collect()
        } else {
            let mut n = 0;
            lines.iter().map(|l| {
                if trim_js(l).is_empty() && lines.len() > 1 { return l.to_vec(); }
                let bare: U = if a == Action::Quote {
                    match quote_re(l) { Some(k) => l[k..].to_vec(), None => l.to_vec() }
                } else {
                    let b1: U = match bullet_re(l) { Some(i) => cat(&[&l[..i], &l[i + 2..]]), None => l.to_vec() };
                    match number_re(&b1) { Some((i, d)) => cat(&[&b1[..i], &b1[i + d + 2..]]), None => b1 }
                };
                if a == Action::Quote { return cat(&[&u("> "), &bare]); }
                let ind = lead_ws(&bare);
                n += 1;
                let mk = if a == Action::Bullet { u("- ") } else { u(&format!("{n}. ")) };
                cat(&[&bare[..ind], &mk, &bare[ind..]])
            }).collect()
        }
    };
    let mut replaced: U = Vec::new();
    for (i, l) in out.iter().enumerate() { if i > 0 { replaced.push(0x0a); } replaced.extend_from_slice(l); }
    let next = cat(&[&v[..from], &replaced, &v[to..]]);
    let delta = replaced.len() as isize - (to - from) as isize;
    if s == e {
        let c = (s as isize + if lines.len() == 1 { delta } else { 0 }).min((from + replaced.len()) as isize).max(from as isize) as usize;
        return edit(next, c, c);
    }
    edit(next, from, from + replaced.len())
}

/// Shift+Enter / the newline key on a list line: the next item, or (on an empty item) end the list.
pub fn continue_list(value: &str, sel_start: usize, sel_end: usize) -> Option<Edit> {
    if sel_start != sel_end { return None; }
    let v = u(value);
    let caret = sel_start.min(v.len());
    let ls = (last_nl(&v, caret as isize - 1) + 1) as usize;
    let le = find(&v, 0x0a, caret).unwrap_or(v.len());
    if ls > le { return None; }
    let line = &v[ls..le];
    // ^(\s*)([-*]|(\d{1,9})\.) (.*)$
    let ind = lead_ws(line);
    let (mk_len, num): (usize, Option<u64>) = if line.get(ind).is_some_and(|&c| c == b'-' as u16 || c == b'*' as u16) { (1, None) } else {
        let d = line[ind..].iter().take_while(|&&c| (0x30..=0x39).contains(&c)).count();
        if !(1..=9).contains(&d) || line.get(ind + d) != Some(&(b'.' as u16)) { return None; }
        (d + 1, s_(&line[ind..ind + d]).parse().ok())
    };
    if line.get(ind + mk_len) != Some(&0x20) { return None; }
    let rest = &line[ind + mk_len + 1..];
    if rest.iter().any(|&c| matches!(c, 0x0d | 0x2028 | 0x2029)) { return None; }
    let prefix = ind + mk_len + 1;
    if caret < ls + prefix { return None; }
    if trim_js(rest).is_empty() { return Some(edit(cat(&[&v[..ls], &v[le..]]), ls, ls)); }
    let next_marker = match num { Some(n) => u(&format!("{}.", n + 1)), None => line[ind..ind + 1].to_vec() };
    let ins = cat(&[&u("\n"), &line[..ind], &next_marker, &u(" ")]);
    Some(edit(cat(&[&v[..caret], &ins, &v[caret..]]), caret + ins.len(), caret + ins.len()))
}

/// Apply any toolbar action (desktop `applyFormat`).
pub fn apply_format(value: &str, sel_start: usize, sel_end: usize, a: Action) -> Edit {
    match a {
        Action::CodeBlock => toggle_code_block(value, sel_start, sel_end),
        Action::Link => insert_link(value, sel_start, sel_end),
        Action::Quote | Action::Bullet | Action::Number | Action::Heading => toggle_line_prefix(value, sel_start, sel_end, a),
        _ => toggle_inline(value, sel_start, sel_end, a),
    }
}

// ── Size spans ──────────────────────────────────────────────────────────────

const TAGS: [(&str, &str, &str); 2] = [("small", "[small]", "[/small]"), ("large", "[large]", "[/large]")];

fn find_seq(v: &[u16], p: &[u16], from: usize) -> Option<usize> {
    if p.len() > v.len() { return None; }
    (from..=v.len() - p.len()).find(|&i| v[i..i + p.len()] == *p)
}

/// The innermost size span (as the parser pairs them: an opener with the NEXT closer of its tag)
/// that encloses [s, e): (tag index, opener at, closer at).
fn enclosing(v: &[u16], s: usize, e: usize) -> Option<(usize, usize, usize)> {
    let mut best: Option<(usize, usize, usize)> = None;
    for (ti, (_, open, close)) in TAGS.iter().enumerate() {
        let (o, c) = (u(open), u(close));
        let mut at = 0;
        while let Some(op) = find_seq(v, &o, at) {
            at = op + 1;
            if op > 0 && v[op - 1] == b'\\' as u16 { continue; }
            let Some(cl) = find_seq(v, &c, op + o.len()) else { break };
            if op + o.len() <= s && e <= cl && best.is_none_or(|b| op > b.1) { best = Some((ti, op, cl)); }
        }
    }
    best
}

/// Where the text of each line in [s, e) starts after its block prefix (`- `, `1. `, `# `, `> `, `-# `).
fn content_start(line: &[u16]) -> usize {
    let mut k = 0;
    if let Some(q) = quote_re(line) { if q == 2 { k = 2; } }
    let l = &line[k..];
    if let Some(i) = bullet_re(l) { return k + i + 2; }
    if let Some((i, d)) = number_re(l) { return k + i + d + 2; }
    if let Some(h) = heading_re(l) { return k + h + 1; }
    if l.starts_with(&u("-# ")) { return k + 3; }
    k
}

/// Give [s, e) a text size (None = normal), the way desktop's size picker does: the selection, or
/// (with nothing selected) what is typed next. Absolute: a size inside another replaces it.
pub fn set_size(value: &str, sel_start: usize, sel_end: usize, size: Option<&str>) -> Edit {
    let v = u(value);
    let s = sel_start.min(sel_end).min(v.len());
    let e = sel_start.max(sel_end).min(v.len());
    let tag = size.and_then(|z| TAGS.iter().position(|t| t.0 == z));
    let wrap = |inner: &[u16], ti: Option<usize>| -> U {
        match ti { Some(t) => cat(&[&u(TAGS[t].1), inner, &u(TAGS[t].2)]), None => inner.to_vec() }
    };
    // Selection exactly covering a span's markers: `[large]x[/large]` selected.
    for (ti, (_, open, close)) in TAGS.iter().enumerate() {
        let (o, c) = (u(open), u(close));
        let sel = &v[s..e];
        if sel.len() >= o.len() + c.len() && sel.starts_with(&o) && sel.ends_with(&c) && find_seq(sel, &c, o.len()) == Some(sel.len() - c.len()) {
            let inner = &sel[o.len()..sel.len() - c.len()];
            let w = wrap(inner, tag);
            let off = if tag.is_some() { TAGS[tag.unwrap()].1.len() } else { 0 };
            let _ = ti;
            return edit(cat(&[&v[..s], &w, &v[e..]]), s + off, s + off + inner.len());
        }
    }
    if let Some((ti, op, cl)) = enclosing(&v, s, e) {
        let (o, c) = (u(TAGS[ti].1), u(TAGS[ti].2));
        if tag == Some(ti) && s != e { return edit(v.clone(), s, e); }
        let before = &v[op + o.len()..s];
        let after = &v[e..cl];
        let mut out = v[..op].to_vec();
        if !before.is_empty() { out.extend(cat(&[&o, before, &c])); }
        let mid_open = if let Some(t) = tag { TAGS[t].1.len() } else { 0 };
        let start = out.len() + mid_open;
        out.extend(wrap(&v[s..e], tag));
        if !after.is_empty() { out.extend(cat(&[&o, after, &c])); }
        out.extend_from_slice(&v[cl + c.len()..]);
        return edit(out, start, start + (e - s));
    }
    let Some(t) = tag else { return edit(v.clone(), s, e) };
    if s == e {
        let o = u(TAGS[t].1);
        return edit(cat(&[&v[..s], &o, &u(TAGS[t].2), &v[s..]]), s + o.len(), s + o.len());
    }
    // One span per line (a span cannot cross a list item / heading line); prefixes stay outside.
    let mut out = v[..s].to_vec();
    let mut new_s = None;
    let mut new_e = s;
    let mut ls = s;
    let mut pos = s;
    loop {
        let le = find(&v, 0x0a, pos).unwrap_or(v.len()).min(e);
        let line_start = (last_nl(&v, ls as isize - 1) + 1) as usize;
        let cs = (line_start + content_start(&v[line_start..find(&v, 0x0a, line_start).unwrap_or(v.len())])).max(pos);
        let cs = cs.min(le);
        out.extend_from_slice(&v[pos..cs]);
        let seg = &v[cs..le];
        if !seg.is_empty() {
            let o = u(TAGS[t].1);
            if new_s.is_none() { new_s = Some(out.len() + o.len()); }
            out.extend(o);
            out.extend_from_slice(seg);
            new_e = out.len();
            out.extend(u(TAGS[t].2));
        }
        if le >= e { break; }
        out.push(0x0a);
        pos = le + 1;
        ls = pos;
    }
    out.extend_from_slice(&v[e..]);
    let ns = new_s.unwrap_or(s);
    edit(out, ns, new_e.max(ns))
}

// ── What is on at the caret, and the field's own styling ────────────────────

/// Styles on across the selection (or at the caret), for the toolbar's pressed buttons, and the
/// size there ("small" / "large" / "normal" / "mixed").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Active { pub actions: Vec<String>, pub heading_level: u8, pub size: String }

pub fn active_at(value: &str, sel_start: usize, sel_end: usize) -> Active {
    let v = u(value);
    let s = sel_start.min(sel_end).min(v.len());
    let e = sel_start.max(sel_end).min(v.len());
    let (_, spans) = parse_with_spans(value);
    // The positions examined: the selection's non-space, non-syntax characters, or the caret's left neighbour.
    let marker = |i: usize| spans.iter().any(|sp| sp.style == SrcStyle::Marker && sp.start <= i && i < sp.end);
    let mut pos: Vec<usize> = (s..e).filter(|&i| !js_space(v[i]) && !marker(i)).collect();
    if s == e {
        // Inside an empty pair `**|**` (toggled for typing): read the delimiters around the caret.
        let c = s;
        let l = |n: &str| v[..c].ends_with(&u(n)) && v[c..].starts_with(&u(n));
        let mut a: Vec<String> = Vec::new();
        if l("***") { a.push("bold".into()); a.push("italic".into()); } else if l("**") { a.push("bold".into()); } else if l("*") { a.push("italic".into()); }
        if l("__") { a.push("underline".into()); }
        if l("~~") { a.push("strike".into()); }
        if l("||") { a.push("spoiler".into()); }
        if l("`") { a.push("code".into()); }
        let size = if v[..c].ends_with(&u("[large]")) && v[c..].starts_with(&u("[/large]")) { Some("large") } else if v[..c].ends_with(&u("[small]")) && v[c..].starts_with(&u("[/small]")) { Some("small") } else { None };
        if !a.is_empty() || size.is_some() {
            let mut act = line_active(&v, s);
            act.actions.extend(a);
            act.size = size.unwrap_or("normal").into();
            return act;
        }
    }
    if pos.is_empty() {
        // Caret: inside an empty pair `**|**` counts as on (toggled for typing).
        let c = s;
        let mut probe = None;
        for k in (0..c).rev() { if !marker(k) { probe = Some(k); break; } if v[k] == 0x0a { break; } }
        let inside_marker_pair = c > 0 && c < v.len() && marker(c - 1) && marker(c);
        if inside_marker_pair { probe = None; }
        pos = probe.into_iter().collect();
        if inside_marker_pair {
            // The pair itself: style spans that END at its opener and START at its closer don't exist (empty content),
            // so read the delimiters directly.
            let mut a = Vec::new();
            let l = |n: &str| v[..c].ends_with(&u(n)) && v[c..].starts_with(&u(n));
            if l("***") { a.push("bold".into()); a.push("italic".into()); } else if l("**") { a.push("bold".into()); } else if l("*") { a.push("italic".into()); }
            if l("__") { a.push("underline".into()); }
            if l("~~") { a.push("strike".into()); }
            if l("||") { a.push("spoiler".into()); }
            if l("`") { a.push("code".into()); }
            let size = if v[..c].ends_with(&u("[large]")) && v[c..].starts_with(&u("[/large]")) { "large" } else if v[..c].ends_with(&u("[small]")) && v[c..].starts_with(&u("[/small]")) { "small" } else { "normal" };
            let mut act = line_active(&v, s);
            act.actions.extend(a);
            act.size = size.into();
            return act;
        }
    }
    let on = |st: SrcStyle| !pos.is_empty() && pos.iter().all(|&i| spans.iter().any(|sp| sp.style == st && sp.start <= i && i < sp.end));
    let mut act = line_active(&v, s);
    for (st, id) in [(SrcStyle::Bold, "bold"), (SrcStyle::Italic, "italic"), (SrcStyle::Underline, "underline"), (SrcStyle::Strike, "strike"), (SrcStyle::Spoiler, "spoiler"), (SrcStyle::Code, "code"), (SrcStyle::CodeBlock, "codeBlock")] {
        if on(st) && !act.actions.iter().any(|a| a == id) { act.actions.push(id.into()); }
    }
    let size_of = |i: usize| -> &'static str {
        // Innermost wins: the LAST recorded span covering i is the innermost (recorded after its children? no: before) —
        // pick the shortest covering span.
        spans.iter().filter(|sp| matches!(sp.style, SrcStyle::Small | SrcStyle::Large) && sp.start <= i && i < sp.end)
            .min_by_key(|sp| sp.end - sp.start).map(|sp| if sp.style == SrcStyle::Small { "small" } else { "large" }).unwrap_or("normal")
    };
    act.size = if pos.is_empty() { "normal".into() } else {
        let first = size_of(pos[0]);
        if pos.iter().all(|&i| size_of(i) == first) { first.into() } else { "mixed".into() }
    };
    act
}

fn line_active(v: &[u16], at: usize) -> Active {
    let ls = (last_nl(v, at as isize - 1) + 1) as usize;
    let le = find(v, 0x0a, ls).unwrap_or(v.len());
    let line = &v[ls.min(le)..le];
    let mut a = Active::default();
    let mut l = line;
    if let Some(q) = quote_re(line) { if q == 2 { a.actions.push("quote".into()); l = &line[2..]; } }
    if bullet_re(l).is_some() { a.actions.push("bullet".into()); }
    if number_re(l).is_some() { a.actions.push("number".into()); }
    if let Some(h) = heading_re(l) { if l.len() > h + 1 { a.actions.push("heading".into()); a.heading_level = h as u8; } }
    a
}

/// One styled stretch of the composer's text (UTF-16 offsets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpan { pub start: usize, pub end: usize, pub style: SrcStyle }

/// How to draw the composer's own text in place: the parser's spans over the draft.
pub fn field_spans(value: &str) -> Vec<FieldSpan> {
    if value.is_empty() || !value.encode_utf16().any(|c| matches!(c, 0x2a | 0x5f | 0x7e | 0x7c | 0x60 | 0x5c | 0x5b | 0x3c | 0x23 | 0x3e | 0x2d) || (0x30..=0x39).contains(&c)) {
        return Vec::new();
    }
    parse_with_spans(value).1.into_iter().map(|s| FieldSpan { start: s.start, end: s.end, style: s.style }).collect()
}
