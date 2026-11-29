//! Desktop `utils/formatting/highlight.ts`: the small in-house highlighter for fenced code blocks.
//! One linear scan (every step consumes at least one unit); blocks above HIGHLIGHT_MAX_CHARS stay
//! plain. Works on UTF-16 units like the JavaScript (`[A-Za-z_$À-￿]` identifiers).

use std::collections::HashSet;
use std::sync::OnceLock;

pub const HIGHLIGHT_MAX_CHARS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tok { Kw, Str, Num, Com, Lit, Fn, Type, Prop, Tag, Attr, Add, Del, Meta }

impl Tok {
    pub fn id(self) -> &'static str {
        match self {
            Tok::Kw => "kw", Tok::Str => "str", Tok::Num => "num", Tok::Com => "com", Tok::Lit => "lit", Tok::Fn => "fn",
            Tok::Type => "type", Tok::Prop => "prop", Tok::Tag => "tag", Tok::Attr => "attr", Tok::Add => "add", Tok::Del => "del", Tok::Meta => "meta",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HlSeg { pub text: String, pub kind: Option<Tok> }

#[derive(PartialEq, Eq, Clone, Copy)]
enum Which { Js, Python, Rust, Go, Java, C, Cs, Sh, Sql, Css, Json, Yaml, Lua }

struct Spec {
    which: Which,
    keywords: HashSet<&'static str>,
    literals: HashSet<&'static str>,
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
    quotes: &'static str,
    caps_are_types: bool,
    meta_prefix: Option<u16>,
}

fn words(s: &'static str) -> HashSet<&'static str> { s.split_whitespace().collect() }

const JS_KW: &str = "await break case catch class const continue debugger default delete do else enum export extends
    finally for from function if import in instanceof let new of return static super switch this throw try typeof var
    void while with yield async get set as interface type implements private protected public readonly declare
    namespace abstract keyof satisfies infer is";
const C_LIKE_KW: &str = "auto break case char const continue default do double else enum extern float for goto if inline int
    long register return short signed sizeof static struct switch typedef union unsigned void volatile while class
    namespace template typename public private protected virtual override new delete this throw try catch using
    operator friend constexpr nullptr bool include define";
const SLASH_BLOCK: &[(&str, &str)] = &[("/*", "*/")];

fn spec(w: Which) -> &'static Spec {
    static SPECS: OnceLock<Vec<Spec>> = OnceLock::new();
    let all = SPECS.get_or_init(|| {
        let mk = |which, kw: &'static str, lit: &'static str, line: &'static [&'static str], block: &'static [(&'static str, &'static str)], quotes: &'static str, caps: bool, meta: Option<char>| Spec {
            which, keywords: words(kw), literals: words(lit), line, block, quotes, caps_are_types: caps, meta_prefix: meta.map(|c| c as u16),
        };
        vec![
            mk(Which::Js, JS_KW, "true false null undefined NaN Infinity", &["//"], SLASH_BLOCK, "'\"`", true, None),
            mk(Which::Python, "and as assert async await break class continue def del elif else except finally for from global if
            import in is lambda nonlocal not or pass raise return try while with yield match case print self", "True False None", &["#"], &[], "'\"", true, Some('@')),
            mk(Which::Rust, "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move
            mut pub ref return self Self static struct super trait type unsafe use where while macro_rules", "true false None Some Ok Err", &["//"], SLASH_BLOCK, "\"", true, Some('#')),
            mk(Which::Go, "break case chan const continue default defer else fallthrough for func go goto if import interface map
            package range return select struct switch type var", "true false nil iota", &["//"], SLASH_BLOCK, "\"`'", true, None),
            mk(Which::Java, "abstract assert boolean break byte case catch char class const continue default do double else enum
            extends final finally float for goto if implements import instanceof int interface long native new package
            private protected public return short static strictfp super switch synchronized this throw throws transient
            try void volatile while var record sealed permits yield fun val when object companion data override open
            internal lateinit", "true false null", &["//"], SLASH_BLOCK, "'\"", true, Some('@')),
            mk(Which::C, C_LIKE_KW, "true false NULL nullptr", &["//"], SLASH_BLOCK, "'\"", true, Some('#')),
            mk(Which::Cs, "abstract as async await base bool break byte case catch char checked class const continue decimal default
            delegate do double else enum event explicit extern finally fixed float for foreach goto if implicit in int
            interface internal is lock long namespace new object operator out override params private protected public
            readonly ref return sbyte sealed short sizeof stackalloc static string struct switch this throw try typeof
            uint ulong unchecked unsafe ushort using var virtual void volatile while record get set init", "true false null", &["//"], SLASH_BLOCK, "'\"", true, Some('#')),
            mk(Which::Sh, "if then else elif fi for while until do done case esac in function return exit export local readonly
            echo cd sudo set unset source alias shift", "true false", &["#"], &[], "'\"", false, Some('$')),
            mk(Which::Sql, "select from where insert into values update set delete create table index view drop alter add column
            primary key foreign references join left right inner outer full on group by order having limit offset as
            distinct and or not null is in exists between like union all case when then else end begin commit rollback
            returning default constraint unique check cascade with recursive desc asc", "true false null", &["--"], SLASH_BLOCK, "'\"", false, None),
            mk(Which::Css, "important media supports keyframes import from to and not only screen", "", &[], SLASH_BLOCK, "'\"", false, None),
            mk(Which::Json, "", "true false null", &[], &[], "\"", false, None),
            mk(Which::Yaml, "", "true false null yes no on off ~", &["#"], &[], "'\"", false, None),
            mk(Which::Lua, "and break do else elseif end for function goto if in local not or repeat return then until while", "true false nil", &["--"], &[], "'\"", false, None),
        ]
    });
    all.iter().find(|s| s.which == w).unwrap()
}

enum Hl { Code(Which), Html, Diff }

fn highlighter_for(lang: Option<&str>) -> Option<Hl> {
    let l = lang?.to_lowercase();
    Some(match l.as_str() {
        "js" | "javascript" | "jsx" | "mjs" | "cjs" | "ts" | "typescript" | "tsx" => Hl::Code(Which::Js),
        "py" | "python" | "python3" => Hl::Code(Which::Python),
        "rs" | "rust" => Hl::Code(Which::Rust),
        "go" | "golang" => Hl::Code(Which::Go),
        "java" | "kt" | "kotlin" | "scala" | "swift" | "dart" => Hl::Code(Which::Java),
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "objc" => Hl::Code(Which::C),
        "cs" | "csharp" | "c#" => Hl::Code(Which::Cs),
        "sh" | "bash" | "shell" | "zsh" | "console" | "ps1" | "powershell" => Hl::Code(Which::Sh),
        "sql" | "postgres" | "postgresql" | "mysql" | "sqlite" => Hl::Code(Which::Sql),
        "css" | "scss" | "less" => Hl::Code(Which::Css),
        "json" | "jsonc" | "json5" => Hl::Code(Which::Json),
        "yaml" | "yml" | "toml" | "ini" => Hl::Code(Which::Yaml),
        "lua" => Hl::Code(Which::Lua),
        "html" | "xml" | "svg" | "vue" => Hl::Html,
        "diff" | "patch" => Hl::Diff,
        _ => return None,
    })
}

struct Out { segs: Vec<(Vec<u16>, Option<Tok>)> }
impl Out {
    fn push(&mut self, t: &[u16], kind: Option<Tok>) {
        if t.is_empty() { return; }
        if let Some(last) = self.segs.last_mut() { if last.1 == kind { last.0.extend_from_slice(t); return; } }
        self.segs.push((t.to_vec(), kind));
    }
    fn done(self) -> Vec<HlSeg> { self.segs.into_iter().map(|(t, kind)| HlSeg { text: String::from_utf16_lossy(&t), kind }).collect() }
}

fn sw(s: &[u16], i: usize, p: &str) -> bool {
    let p: Vec<u16> = p.encode_utf16().collect();
    i + p.len() <= s.len() && s[i..i + p.len()] == p[..]
}
fn find(s: &[u16], p: &str, from: usize) -> Option<usize> {
    let p: Vec<u16> = p.encode_utf16().collect();
    if from > s.len() { return None; }
    (from..=s.len().saturating_sub(p.len())).find(|&i| i + p.len() <= s.len() && s[i..i + p.len()] == p[..])
}
fn find_unit(s: &[u16], c: u16, from: usize) -> Option<usize> { s.get(from..)?.iter().position(|&x| x == c).map(|p| p + from) }

fn ident_start(c: u16) -> bool { matches!(c, 0x41..=0x5a | 0x61..=0x7a | 0x5f | 0x24) || c >= 0xc0 }
fn ident(c: u16) -> bool { ident_start(c) || (0x30..=0x39).contains(&c) }
fn digit(c: u16) -> bool { (0x30..=0x39).contains(&c) }
fn hex(c: u16) -> bool { digit(c) || matches!(c, 0x41..=0x46 | 0x61..=0x66) }
fn alpha(c: u16) -> bool { matches!(c, 0x41..=0x5a | 0x61..=0x7a) }
const US: u16 = b'_' as u16;

/// `(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)[a-zA-Z]{0,4}` at `i`.
fn number_len(s: &[u16], i: usize) -> Option<usize> {
    let g = |k: usize| s.get(k).copied().unwrap_or(0);
    let mut j;
    let x = g(i + 1);
    let alt1 = if g(i) == b'0' as u16 && (x == b'x' as u16 || x == b'X' as u16) && (hex(g(i + 2)) || g(i + 2) == US) {
        j = i + 2; while hex(g(j)) || g(j) == US { j += 1; } Some(j)
    } else { None };
    let alt2 = if alt1.is_none() && g(i) == b'0' as u16 && (x == b'b' as u16 || x == b'B' as u16) && matches!(g(i + 2), 0x30 | 0x31 | US) {
        j = i + 2; while matches!(g(j), 0x30 | 0x31 | US) { j += 1; } Some(j)
    } else { None };
    let end = match alt1.or(alt2) {
        Some(e) => e,
        None => {
            if !digit(g(i)) { return None; }
            j = i + 1;
            while digit(g(j)) || g(j) == US { j += 1; }
            if g(j) == b'.' as u16 && digit(g(j + 1)) { j += 2; while digit(g(j)) || g(j) == US { j += 1; } }
            if g(j) == b'e' as u16 || g(j) == b'E' as u16 {
                let mut k = j + 1;
                if g(k) == b'+' as u16 || g(k) == b'-' as u16 { k += 1; }
                if digit(g(k)) { while digit(g(k)) { k += 1; } j = k; }
            }
            j
        }
    };
    let mut e = end;
    while e < s.len() && e - end < 4 && alpha(s[e]) { e += 1; }
    Some(e - i)
}

fn scan_code(code: &[u16], spec: &Spec, out: &mut Out) {
    let n = code.len();
    let mut i = 0;
    let mut line_start = true;
    let quotes: Vec<u16> = spec.quotes.encode_utf16().collect();
    while i < n {
        let ch = code[i];
        if ch == 0x0a { out.push(&code[i..i + 1], None); i += 1; line_start = true; continue; }
        if line_start && spec.meta_prefix == Some(ch) && ch != b'$' as u16 {
            let mut e = i + 1;
            while e < n && ident(code[e]) { e += 1; }
            out.push(&code[i..e], Some(Tok::Meta));
            i = e;
            line_start = false;
            continue;
        }
        if ch != 0x20 && ch != 0x09 { line_start = false; }
        if let Some(_lc) = spec.line.iter().find(|lc| sw(code, i, lc)) {
            let end = find_unit(code, 0x0a, i).unwrap_or(n);
            out.push(&code[i..end], Some(Tok::Com));
            i = end;
            continue;
        }
        if let Some((open, close)) = spec.block.iter().find(|(o, _)| sw(code, i, o)) {
            let end = find(code, close, i + open.len()).map(|e| e + close.len()).unwrap_or(n);
            out.push(&code[i..end], Some(Tok::Com));
            i = end;
            continue;
        }
        if quotes.contains(&ch) {
            let mut j = i + 1;
            while j < n && code[j] != ch {
                if code[j] == b'\\' as u16 { j += 2; } else if code[j] == 0x0a && ch != b'`' as u16 { break; } else { j += 1; }
            }
            let end = n.min(if j < n && code[j] == ch { j + 1 } else { j });
            let mut k = end;
            while k < n && (code[k] == 0x20 || code[k] == 0x09) { k += 1; }
            let key = code.get(k) == Some(&(b':' as u16)) && matches!(spec.which, Which::Json | Which::Yaml);
            out.push(&code[i..end], Some(if key { Tok::Prop } else { Tok::Str }));
            i = end;
            continue;
        }
        if digit(ch) {
            if let Some(l) = number_len(code, i) { out.push(&code[i..i + l], Some(Tok::Num)); i += l; continue; }
        }
        if ident_start(ch) {
            let mut end = i + 1;
            while end < n && ident(code[end]) { end += 1; }
            let word = String::from_utf16_lossy(&code[i..end]);
            let lower = if spec.which == Which::Sql { word.to_lowercase() } else { word.clone() };
            let kind = if spec.keywords.contains(lower.as_str()) { Some(Tok::Kw) } else if spec.literals.contains(lower.as_str()) { Some(Tok::Lit) } else {
                let mut k = end;
                while k < n && code[k] == 0x20 { k += 1; }
                if code.get(k) == Some(&(b'(' as u16)) { Some(Tok::Fn) }
                else if spec.which == Which::Yaml && code.get(k) == Some(&(b':' as u16)) { Some(Tok::Prop) }
                else if spec.caps_are_types && (0x41..=0x5a).contains(&code[i]) && end - i > 1 { Some(Tok::Type) }
                else { None }
            };
            out.push(&code[i..end], kind);
            i = end;
            continue;
        }
        out.push(&code[i..i + 1], None);
        i += 1;
    }
}

fn scan_markup(code: &[u16], out: &mut Out) {
    let n = code.len();
    let mut i = 0;
    let is = |c: u16, set: &str| set.encode_utf16().any(|x| x == c);
    let tag_name = |c: u16| alpha(c) || digit(c) || is(c, "/!?:._-");
    let attr_start = |c: u16| alpha(c) || is(c, "_:@-");
    let attr = |c: u16| alpha(c) || digit(c) || is(c, "_:.@-");
    while i < n {
        if sw(code, i, "<!--") {
            let end = find(code, "-->", i + 4).map(|e| e + 3).unwrap_or(n);
            out.push(&code[i..end], Some(Tok::Com));
            i = end;
            continue;
        }
        if code[i] == b'<' as u16 && code.get(i + 1).is_some_and(|&c| alpha(c) || is(c, "/!?")) {
            let mut j = i + 1;
            while j < n && tag_name(code[j]) { j += 1; }
            out.push(&code[i..j], Some(Tok::Tag));
            while j < n && code[j] != b'>' as u16 {
                let c = code[j];
                if c == b'"' as u16 || c == b'\'' as u16 {
                    let k = find_unit(code, c, j + 1).map(|k| k + 1).unwrap_or(n);
                    out.push(&code[j..k], Some(Tok::Str));
                    j = k;
                } else if attr_start(c) {
                    let mut k = j;
                    while k < n && attr(code[k]) { k += 1; }
                    out.push(&code[j..k], Some(Tok::Attr));
                    j = k;
                } else {
                    out.push(&code[j..j + 1], None);
                    j += 1;
                }
            }
            if j < n { out.push(&code[j..j + 1], Some(Tok::Tag)); j += 1; }
            i = j;
            continue;
        }
        let j = find_unit(code, b'<' as u16, i + 1).unwrap_or(n);
        out.push(&code[i..j], None);
        i = j;
    }
}

fn scan_diff(code: &[u16], out: &mut Out) {
    let mut s = 0;
    while s < code.len() {
        let e = find_unit(code, 0x0a, s).map(|e| e + 1).unwrap_or(code.len());
        let line = &code[s..e];
        let c = line[0];
        out.push(line, if c == b'+' as u16 { Some(Tok::Add) } else if c == b'-' as u16 { Some(Tok::Del) } else if c == b'@' as u16 { Some(Tok::Meta) } else { None });
        s = e;
    }
}

/// Segments for a code block, or one plain segment when there is no highlighter (or it is too big).
pub fn highlight(code: &str, lang: Option<&str>) -> Vec<HlSeg> {
    let u: Vec<u16> = code.encode_utf16().collect();
    let which = highlighter_for(lang);
    let Some(which) = which.filter(|_| u.len() <= HIGHLIGHT_MAX_CHARS) else { return vec![HlSeg { text: code.to_owned(), kind: None }] };
    let mut out = Out { segs: Vec::new() };
    match which {
        Hl::Html => scan_markup(&u, &mut out),
        Hl::Diff => scan_diff(&u, &mut out),
        Hl::Code(w) => scan_code(&u, spec(w), &mut out),
    }
    out.done()
}
