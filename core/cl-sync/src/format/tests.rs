//! Desktop's answers (`test-vectors/formatting-*.json`, made by `tools/format-vectors/gen.sh`
//! from desktop's own code) compared case by case, plus desktop's readable asserts and its
//! adversarial (hostile input) budgets.

use super::compose::{self, Action};
use super::highlight::highlight;
use super::link_safety::masked_link_check;
use super::markdown::*;
use super::plain::*;
use super::wire;
use serde_json::{json, Value};
use std::time::Instant;

fn vectors(name: &str) -> Value {
    let p = format!("{}/../../test-vectors/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&p).expect("vector file")).unwrap()
}

/// Desktop omits `clipped` and writes `sub: null`; serde_json compares structurally.
#[test]
fn parser_matches_desktop_on_every_vector() {
    let v = vectors("formatting-markdown.json");
    let cases = v["cases"].as_array().unwrap();
    assert!(cases.len() > 2000);
    let mut bad = Vec::new();
    for c in cases {
        let input = c["in"].as_str().unwrap();
        let got = blocks_json(&parse_message(input));
        if got != c["out"] { bad.push((input.to_owned(), c["out"].clone(), got)); }
    }
    if let Some((i, want, got)) = bad.first() {
        panic!("{} of {} differ; first: {:?}\nwant {}\ngot  {}", bad.len(), cases.len(), i, want, got);
    }
}

#[test]
fn plain_text_embeds_and_shared_links_match_desktop() {
    let v = vectors("formatting-plain.json");
    let mut n = 0;
    for c in v["cases"].as_array().unwrap() {
        let i = c["in"].as_str().unwrap();
        assert_eq!(strip_formatting(i), c["strip"].as_str().unwrap(), "strip {i:?}");
        assert_eq!(json!(embed_urls_of(i)), c["embeds"], "embeds {i:?}");
        assert_eq!(json!(shared_links_of(i)), c["shared"], "shared {i:?}");
        assert_eq!(to_plain_text(i), c["preview"].as_str().unwrap(), "preview {i:?}");
        n += 1;
    }
    assert!(n >= 900);
}

#[test]
fn highlighter_matches_desktop() {
    let v = vectors("formatting-highlight.json");
    for c in v["cases"].as_array().unwrap() {
        let code = c["code"].as_str().unwrap();
        let lang = c["lang"].as_str();
        let got: Vec<Value> = highlight(code, lang).into_iter().map(|s| json!({ "text": s.text, "kind": s.kind.map(|k| k.id()) })).collect();
        assert_eq!(Value::Array(got), c["segs"], "{lang:?} {code:?}");
    }
}

#[test]
fn masked_link_check_matches_desktop() {
    let v = vectors("formatting-links.json");
    for c in v["cases"].as_array().unwrap() {
        let r = masked_link_check(c["label"].as_str().unwrap(), c["url"].as_str().unwrap());
        let got = json!({ "targetHost": r.target_host, "labelHost": r.label_host, "deceptive": r.deceptive, "punycode": r.punycode });
        assert_eq!(got, c["out"], "{} -> {}", c["label"], c["url"]);
    }
}

#[test]
fn composer_edits_match_desktop() {
    let v = vectors("formatting-compose.json");
    let mut n = 0;
    for c in v["edits"].as_array().unwrap() {
        let value = c["value"].as_str().unwrap();
        let (s, e) = (c["s"].as_u64().unwrap() as usize, c["e"].as_u64().unwrap() as usize);
        let a = Action::from_id(c["action"].as_str().unwrap()).unwrap();
        let r = compose::apply_format(value, s, e, a);
        let got = json!({ "value": r.value, "selStart": r.sel_start, "selEnd": r.sel_end });
        assert_eq!(got, c["out"], "{a:?} on {value:?} [{s},{e})");
        n += 1;
    }
    for c in v["cont"].as_array().unwrap() {
        let value = c["value"].as_str().unwrap();
        let caret = c["caret"].as_u64().unwrap() as usize;
        let got = compose::continue_list(value, caret, caret).map(|r| json!({ "value": r.value, "selStart": r.sel_start, "selEnd": r.sel_end })).unwrap_or(Value::Null);
        assert_eq!(got, c["out"], "continue {value:?} @{caret}");
    }
    assert!(n > 4000);
}

/// The phone composer's markup for "this range has this style", sent through `wire::outgoing`,
/// is byte for byte what desktop's WYSIWYG composer sends for the same formatting.
#[test]
fn phone_sends_what_desktop_sends() {
    let v = vectors("formatting-wire.json");
    let mut n = 0;
    for c in v["wire"].as_array().unwrap() {
        let text = c["text"].as_str().unwrap();
        let (s, e) = (c["s"].as_u64().unwrap() as usize, c["e"].as_u64().unwrap() as usize);
        let mut value = text.to_owned();
        let (mut a, mut b) = (s, e);
        for op in c["ops"].as_array().unwrap() {
            let op = op.as_str().unwrap();
            let r = match op {
                "small" | "large" => compose::set_size(&value, a, b, Some(op)),
                "bullet" | "number" | "quote" | "heading" | "codeBlock" => compose::apply_format(&value, a, b, Action::from_id(op).unwrap()),
                _ => compose::apply_format(&value, a, b, Action::from_id(op).unwrap()),
            };
            value = r.value;
            a = r.sel_start;
            b = r.sel_end;
        }
        let (out, size) = wire::outgoing(&value);
        assert_eq!(out, c["wire"].as_str().unwrap(), "ops {:?} on {text:?} [{s},{e}) composed {value:?}", c["ops"]);
        assert_eq!(size.map(|z| z.id()), c["size"].as_str(), "size for {value:?}");
        n += 1;
    }
    for c in v["uniform"].as_array().unwrap() {
        let (t, size) = wire::extract_uniform_size(c["in"].as_str().unwrap());
        assert_eq!(json!({ "text": t, "size": size.map(|z| z.id()) }), c["out"], "{}", c["in"]);
    }
    assert!(n > 250);
}

// ── Desktop's readable asserts (markdown.test.ts / sizeSpans.test.ts) ───────

fn show_inline(nodes: &[Inline]) -> String {
    nodes.iter().map(|n| match n {
        Inline::Text(v) => v.clone(),
        Inline::Strong(c) => format!("<b>{}</b>", show_inline(c)),
        Inline::Em(c) => format!("<i>{}</i>", show_inline(c)),
        Inline::U(c) => format!("<u>{}</u>", show_inline(c)),
        Inline::Strike(c) => format!("<s>{}</s>", show_inline(c)),
        Inline::Spoiler(c) => format!("<sp>{}</sp>", show_inline(c)),
        Inline::Size { size, c } => format!("<{}>{}</{}>", size.id(), show_inline(c), size.id()),
        Inline::Code(v) => format!("<code>{v}</code>"),
        Inline::CodeBlock { lang, v, .. } => format!("<pre{}>{v}</pre>", lang.as_ref().map(|l| format!(" {l}")).unwrap_or_default()),
        Inline::Link { url, kind, c } => if *kind == LinkKind::Angle { format!("<auto {url}>") } else { format!("<a {url}>{}</a>", show_inline(c)) },
    }).collect()
}
fn show(s: &str) -> String { show_inline(&parse_inline(s)) }

#[test]
fn desktop_inline_examples() {
    assert_eq!(show("**bold**"), "<b>bold</b>");
    assert_eq!(show("_it_"), "<i>it</i>");
    assert_eq!(show("__under__"), "<u>under</u>");
    assert_eq!(show("||secret||"), "<sp>secret</sp>");
    assert_eq!(show("***both***"), "<b><i>both</i></b>");
    assert_eq!(show("___ui___"), "<u><i>ui</i></u>");
    assert_eq!(show("snake_case_name"), "snake_case_name");
    assert_eq!(show("un*frigging*believable"), "un<i>frigging</i>believable");
    assert_eq!(show("2 * 3 * 4"), "2 * 3 * 4");
    assert_eq!(show("\\\\*it*"), "\\<i>it</i>");
    assert_eq!(show("``a ` b``"), "<code>a ` b</code>");
    assert_eq!(show("```js\nconst a = 1;\n```"), "<pre js>const a = 1;</pre>");
    assert_eq!(show("[wiki](https://en.wikipedia.org/wiki/Foo_(bar))"), "<a https://en.wikipedia.org/wiki/Foo_(bar)>wiki</a>");
    assert_eq!(show("[x](javascript:alert(1))"), "[x](javascript:alert(1))");
    assert_eq!(show("see <https://example.com/x>"), "see <auto https://example.com/x>");
    assert_eq!(show("https://example.com/a_b_c"), "https://example.com/a_b_c");
    assert_eq!(show("__a <@u:u1:x__y> b__"), "<u>a <@u:u1:x__y> b</u>");
    assert_eq!(show("[large]big[/large] and [small]tiny[/small]"), "<large>big</large> and <small>tiny</small>");
    assert_eq!(show("\\[large]x[/large]"), "[large]x[/large]");
    assert_eq!(show("[Large]x[/Large]"), "[Large]x[/Large]");
}

#[test]
fn size_spans_are_capped_per_message() {
    let src = "[large]x[/large]".repeat(MAX_SIZE_SPANS + 5);
    let n = parse_inline(&src).iter().filter(|n| matches!(n, Inline::Size { .. })).count();
    assert_eq!(n, MAX_SIZE_SPANS);
}

#[test]
fn spoilers_never_preview() {
    assert_eq!(to_plain_text("the answer is ||42||"), "the answer is [spoiler]");
    assert_eq!(embed_urls_of("||https://e.x/a.png|| https://b.c/d"), vec!["https://b.c/d".to_owned()]);
}

// ── Adversarial: bounded work on hostile input (desktop markdown.adversarial.test.ts) ──

const N: usize = 200_000;
/// Desktop's per-case budget is 2.5 s for JavaScript; a debug build here runs several times
/// slower than release, so the budget is generous — a quadratic pass over 200k is minutes.
const BUDGET_MS: u128 = 8_000;

#[test]
fn adversarial_inputs_stay_linear() {
    let cases: Vec<(&str, String)> = vec![
        ("200k asterisks", "*".repeat(N)),
        ("200k underscores", "_".repeat(N)),
        ("tildes / pipes", "~|".repeat(N / 2)),
        ("unmatched italic openers", "*a ".repeat(N / 3)),
        ("unmatched bold openers", "**a ".repeat(N / 4)),
        ("unmatched underscore openers", " _a".repeat(N / 3)),
        ("whitespace-preceded closers", "a *b *c ".repeat(N / 8)),
        ("alternating ** and *", "***a**b*".repeat(N / 8)),
        ("unclosed brackets", "[".repeat(N)),
        ("brackets with no target", "[a]".repeat(N / 3)),
        ("targets without labels", "](https://x.y)".repeat(N / 14)),
        ("backtick runs", "`a``b```c".repeat(N / 9)),
        ("unclosed fences", "```x\n".repeat(N / 5)),
        ("escapes", "\\*\\_".repeat(N / 4)),
        ("angle brackets", "<http".repeat(N / 5)),
        ("token lookalikes", "<@u:".repeat(N / 4)),
        ("long URL", format!("https://x.com/{}", "a_b*c~d|".repeat(N / 8))),
        ("list markers", "- *\n".repeat(N / 4)),
        ("quote lines", "> **a\n".repeat(N / 7)),
        ("size tags", "[large][small]x".repeat(N / 15)),
    ];
    for (name, src) in cases {
        let t = Instant::now();
        let b = parse_message(&src);
        let _ = strip_formatting(&src);
        let _ = embed_urls_of(&src);
        let ms = t.elapsed().as_millis();
        assert!(ms < BUDGET_MS, "{name}: {ms} ms");
        let _ = b;
    }
}

#[test]
fn deep_nesting_is_capped() {
    fn depth(nodes: &[Inline]) -> usize {
        nodes.iter().map(|n| match n {
            Inline::Strong(c) | Inline::Em(c) | Inline::U(c) | Inline::Strike(c) | Inline::Spoiler(c) | Inline::Size { c, .. } | Inline::Link { c, .. } => 1 + depth(c),
            _ => 0,
        }).max().unwrap_or(0)
    }
    let src = format!("{}x{}", "**__~~||*".repeat(400), "*||~~__**".repeat(400));
    assert!(depth(&parse_inline(&src)) <= MAX_INLINE_DEPTH + 2);
    let src = format!("{}x{}", "||".repeat(5000), "||".repeat(5000));
    assert!(depth(&parse_inline(&src)) <= MAX_INLINE_DEPTH + 1);
    let big = format!("{}{}", "\"unterminated \\\" string ".repeat(800), "/* open comment ".repeat(500));
    let t = Instant::now();
    let _ = highlight(&big, Some("js"));
    let _ = highlight(&"<a b=\"".repeat(3000), Some("html"));
    assert!(t.elapsed().as_millis() < BUDGET_MS);
    assert_eq!(highlight(&"x".repeat(30_000), Some("js")).len(), 1);
}

#[test]
fn composer_spans_and_active_state() {
    let spans = compose::field_spans("a **b** c");
    assert!(spans.iter().any(|s| s.start == 4 && s.end == 5 && s.style == SrcStyle::Bold));
    assert!(spans.iter().any(|s| s.start == 2 && s.end == 4 && s.style == SrcStyle::Marker));
    assert!(spans.iter().any(|s| s.start == 5 && s.end == 7 && s.style == SrcStyle::Marker));
    // Quote / list prefixes map back to the original offsets.
    let spans = compose::field_spans("> **q**\n> r\n- **i**");
    assert!(spans.iter().any(|s| s.style == SrcStyle::Bold && s.start == 4 && s.end == 5), "{spans:?}");
    assert!(spans.iter().any(|s| s.style == SrcStyle::Bold && s.start == 16 && s.end == 17), "{spans:?}");
    let a = compose::active_at("a **bold** c", 5, 5);
    assert!(a.actions.contains(&"bold".to_owned()), "{a:?}");
    let a = compose::active_at("****", 2, 2);
    assert!(a.actions.contains(&"bold".to_owned()), "{a:?}");
    let a = compose::active_at("x [large]big[/large] y", 10, 10);
    assert_eq!(a.size, "large");
    let a = compose::active_at("- item", 3, 3);
    assert!(a.actions.contains(&"bullet".to_owned()));
}

#[test]
fn size_edits() {
    let r = compose::set_size("ship it tonight", 5, 7, Some("large"));
    assert_eq!(r.value, "ship [large]it[/large] tonight");
    assert_eq!((r.sel_start, r.sel_end), (12, 14), "{r:?}");
    // Normal again inside the span splits it.
    let r = compose::set_size(&r.value, 12, 13, None);
    assert_eq!(r.value, "ship i[large]t[/large] tonight");
    let r = compose::set_size("ab", 1, 1, Some("small"));
    assert_eq!((r.value.as_str(), r.sel_start), ("a[small][/small]b", 8));
    // One span per list line, prefixes outside.
    let r = compose::set_size("- a\n- b", 0, 7, Some("large"));
    assert_eq!(r.value, "- [large]a[/large]\n- [large]b[/large]");
    assert_eq!(wire::outgoing(&r.value), ("- a\n- b".to_owned(), Some(SizeTag::Large)));
}

#[test]
fn render_flattens_like_formatted_text() {
    use super::render::*;
    let r = render("plain \\* text", false);
    assert!(r.plain);
    assert_eq!(r.plain_text, "plain * text");
    let r = render("# Title\n> **q** ||s||\n- a\n  - b\n```rs\nfn x() {}\n```\n[docs](https://paypa1.example) tail", false);
    assert!(!r.plain);
    let kinds: Vec<String> = r.blocks.iter().map(|b| format!("{:?}", std::mem::discriminant(&b.kind))).collect();
    assert_eq!(kinds.len(), 6, "{:#?}", r.blocks);
    assert!(matches!(r.blocks[0].kind, RKind::Heading { level: 1 }));
    assert!(r.blocks[1].quote > 0 && r.blocks[1].runs.iter().any(|x| x.bold) && r.blocks[1].runs.iter().any(|x| !x.spoilers.is_empty()));
    assert!(matches!(r.blocks[3].kind, RKind::Item { depth: 1, .. }));
    assert!(matches!(&r.blocks[4].kind, RKind::Code { lang: Some(l), .. } if l == "rs"));
    assert_eq!(r.links.len(), 1);
    assert!(!r.links[0].check.deceptive);
    let r = render("[https://paypal.com](https://paypa1.example)", false);
    assert!(r.links[0].check.deceptive);
}

/// security-1 F-03: a URL followed by a hundred thousand ")" used to take over a minute (quadratic `trim_url`).
#[test]
fn a_url_with_a_huge_run_of_closing_parens_is_linear() {
    let t = Instant::now();
    let text = format!("https://a{}", ")".repeat(200_000));
    assert_eq!(embed_urls_of(&text), vec!["https://a".to_string()]);
    assert_eq!(shared_links_of(&text), vec!["https://a".to_string()]);
    assert!(t.elapsed().as_secs() < 5, "took {:?}", t.elapsed());
    // Balanced parentheses still survive the trim (Wikipedia-style links).
    assert_eq!(embed_urls_of("see https://en.wikipedia.org/wiki/Rust_(language))."), vec!["https://en.wikipedia.org/wiki/Rust_(language)".to_string()]);
}
