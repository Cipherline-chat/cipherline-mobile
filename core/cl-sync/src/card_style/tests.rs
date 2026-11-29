//! Pinned to desktop: `test-vectors/card-style.json` is desktop's own output (tools/card-style-vectors).
use super::*;
use cl_crypto::js_json;

fn vectors() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-vectors/card-style.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("card-style vectors")).unwrap()
}

/// Desktop `cssColor`.
fn css(c: &Rgba) -> String {
    let (r, g, b) = (js_round(c[0]) as i64, js_round(c[1]) as i64, js_round(c[2]) as i64);
    let a = js_round(c[3] * 1000.0) / 1000.0;
    if a >= 1.0 { format!("rgb({r}, {g}, {b})") } else { format!("rgba({r}, {g}, {b}, {})", js_number(a)) }
}

fn stops_css(st: &[Stop]) -> String {
    st.iter().map(|s| format!("{} {}%", css(&s.color), js_number(s.at))).collect::<Vec<_>>().join(", ")
}

/// Our structured result spelled in desktop's `ResolvedCardStyle` shape, so the two compare field for field.
fn desktop_shape(r: &Resolved, theme: &Theme) -> Value {
    let mut o = Map::new();
    let mut layer: Option<String> = None;
    match &r.background {
        Some(Background::Solid(c)) => { o.insert("backgroundColor".into(), css(c).into()); layer = Some(format!("linear-gradient({0}, {0})", css(c))); }
        Some(Background::Linear { repeating, angle, stops }) => {
            let l = format!("{}linear-gradient({}deg, {})", if *repeating { "repeating-" } else { "" }, js_number(*angle), stops_css(stops));
            o.insert("backgroundImage".into(), l.clone().into()); layer = Some(l);
        }
        Some(Background::Radial { repeating, circle, stops }) => {
            let l = format!("{}radial-gradient({}, {})", if *repeating { "repeating-" } else { "" }, if *circle { "circle" } else { "ellipse" }, stops_css(stops));
            o.insert("backgroundImage".into(), l.clone().into()); layer = Some(l);
        }
        None => {}
    }
    match &r.border {
        Some(Border::Gradient { width, angle, stops }) => {
            o.insert("borderWidth".into(), json!([num(*width), num(*width), num(*width), num(*width)]));
            o.insert("borderStyle".into(), "solid".into());
            o.insert("borderColor".into(), json!(["transparent", "transparent", "transparent", "transparent"]));
            let base = rgba_of(theme.background).unwrap();
            let row = css(&[base[0], base[1], base[2], 1.0]);
            let ring = format!("linear-gradient({}deg, {})", js_number(*angle), stops_css(stops));
            let mut layers = vec![];
            let mut clips = vec![];
            if let Some(l) = &layer { layers.push(l.clone()); clips.push("padding-box"); }
            layers.push(format!("linear-gradient({row}, {row})")); clips.push("padding-box");
            layers.push(ring); clips.push("border-box");
            o.insert("backgroundImage".into(), layers.join(", ").into());
            o.insert("backgroundClip".into(), clips.join(", ").into());
            o.remove("backgroundColor");
        }
        Some(Border::Sides { widths, style, colors }) => {
            o.insert("borderWidth".into(), Value::Array(widths.iter().map(|w| num(*w)).collect()));
            o.insert("borderStyle".into(), style.clone().into());
            o.insert("borderColor".into(), Value::Array(colors.iter().map(|c| css(c).into()).collect()));
        }
        None => {}
    }
    o.insert("radius".into(), Value::Array(r.radius.iter().map(|x| num(*x)).collect()));
    o.insert("padding".into(), json!([r.padding.0, r.padding.1]));
    if !r.shadows.is_empty() {
        o.insert("boxShadow".into(), r.shadows.iter().map(|s| format!("{}px {}px {}px {}px {}", js_number(s.x), js_number(s.y), js_number(s.blur), js_number(s.spread), css(&s.color))).collect::<Vec<_>>().join(", ").into());
        o.insert("boxShadowDim".into(), r.shadows.iter().map(|s| format!("{}px {}px {}px {}px {}", js_number(s.x), js_number(s.y), js_number(s.dim_blur), js_number(s.spread), css(&s.dim_color))).collect::<Vec<_>>().join(", ").into());
        let re = r.reach.unwrap();
        o.insert("shadowReach".into(), json!({ "top": num(re[0]), "right": num(re[1]), "bottom": num(re[2]), "left": num(re[3]) }));
    }
    if let Some((w, c)) = &r.stripe { o.insert("stripe".into(), json!({ "width": num(*w), "color": css(c) })); }
    if let Some(c) = &r.text { o.insert("textColor".into(), css(c).into()); }
    if let Some((b, c)) = &r.glow { o.insert("textShadow".into(), format!("0 0 {}px {}", js_number(*b), css(c)).into()); }
    if let Some(a) = &r.align { o.insert("align".into(), a.clone().into()); }
    if let Some(a) = &r.heading_align { o.insert("headingAlign".into(), a.clone().into()); }
    if let Some(l) = r.letter_spacing { o.insert("letterSpacing".into(), num(l)); }
    o.insert("edge".into(), r.edge.into());
    if let Some((n, s)) = &r.animation { o.insert("animation".into(), json!({ "name": n, "seconds": num(*s) })); }
    let mut notes = Map::new();
    if let Some((ratio, to)) = &r.notes.text_adjusted { notes.insert("textAdjusted".into(), json!({ "ratio": num(*ratio), "to": css(to) })); }
    if r.notes.background_dropped { notes.insert("backgroundDropped".into(), true.into()); }
    if r.notes.auto_text { notes.insert("autoText".into(), true.into()); }
    o.insert("notes".into(), Value::Object(notes));
    Value::Object(o)
}

/// Numbers compared by value (desktop's `0.1 + 0.2`-style floats parse back as f64 either way).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

#[test]
fn colours_match_desktop() {
    let v = vectors();
    let cases = v["colours"].as_array().unwrap();
    assert!(cases.len() > 1000);
    for c in cases {
        assert_eq!(parse_color(&c["in"]).map(Value::from).unwrap_or(Value::Null), c["out"], "colour {}", c["in"]);
    }
}

#[test]
fn normalize_matches_desktop_byte_for_byte() {
    let v = vectors();
    let cases = v["normalize"].as_array().unwrap();
    let (mut valid, mut dropped) = (0, 0);
    for c in cases {
        let input: Value = serde_json::from_str(c["in"].as_str().unwrap()).unwrap();
        let ours = normalize(&input);
        let want = &c["out"];
        match &ours {
            Some(s) => {
                valid += 1;
                assert_eq!(js_json::stringify(s), js_json::stringify(want), "normalize {}", c["in"]);
                // Idempotent, under the cap.
                assert_eq!(normalize(s).as_ref(), Some(s));
                assert!(js_json_len(s) <= MAX_BYTES);
                assert_eq!(js_json_len(s), js_json::stringify(s).len());
            }
            None => { dropped += 1; assert!(want.is_null(), "normalize {} -> null, desktop {}", c["in"], want) }
        }
    }
    assert!(valid > 3000 && dropped > 400, "{valid} valid, {dropped} dropped");
}

#[test]
fn resolve_matches_desktop() {
    let v = vectors();
    for c in v["resolve"].as_array().unwrap() {
        for (mode, key) in [(Mode::Full, "full"), (Mode::Static, "static")] {
            let ours = resolve(&c["style"], mode, &DARK).map(|r| desktop_shape(&r, &DARK)).unwrap_or(Value::Null);
            assert!(same(&ours, &c[key]), "resolve {} ({key})\n ours {}\n desk {}", c["style"], ours, c[key]);
        }
    }
    assert!(resolve(&json!({ "v": 1, "text": "#fff" }), Mode::Plain, &DARK).is_none());
}

#[test]
fn edits_gate_flag_and_modes_match_desktop() {
    let v = vectors();
    for c in v["edits"].as_array().unwrap() {
        let mut content = c["content"].clone();
        with_edit(&mut content, &c["edit"]);
        assert!(same(&content, &c["out"]), "edit {} {}", c["content"], c["edit"]);
    }
    for c in v["gate"].as_array().unwrap() {
        let mut content = c["content"].clone();
        gate_by_flag(&mut content, c["isServerChannel"].as_bool().unwrap(), c["styledFlag"] == Value::Bool(true));
        assert_eq!(content, c["out"], "gate {c}");
    }
    for c in v["flag"].as_array().unwrap() {
        assert_eq!(Value::Bool(styled_flag(&c["content"])), c["out"], "flag {}", c["content"]);
    }
    for c in v["modes"].as_array().unwrap() {
        let m = effective_mode(c["user"].as_str(), c["server"].as_str(), c["showPlain"].as_bool().unwrap(), c["reducedMotion"].as_bool().unwrap());
        assert_eq!(m.as_str(), c["out"].as_str().unwrap(), "mode {c}");
    }
}

#[test]
fn templates_are_desktops() {
    let v = vectors();
    let desk = v["templates"].as_array().unwrap();
    assert_eq!(desk.len(), TEMPLATES.len());
    for (t, d) in TEMPLATES.iter().zip(desk) {
        assert_eq!(t.id, d["id"]); assert_eq!(t.label, d["label"]); assert_eq!(t.hint, d["hint"]);
        let ours: Value = serde_json::from_str(t.style).unwrap();
        assert_eq!(js_json::stringify(&ours), js_json::stringify(&d["style"]), "template {}", t.id);
        assert_eq!(normalize(&ours).as_ref(), Some(&ours), "already canonical");
        assert_eq!(label_of(&ours, &[]).as_deref(), Some(t.label));
    }
}

#[test]
fn js_numbers_and_rounding() {
    assert_eq!(js_round(-2.5), -2.0);
    assert_eq!(js_round(2.5), 3.0);
    assert_eq!(js_round(0.49999999999999994), 0.0);
    for (f, s) in [(1e21, "1e+21"), (1e-7, "1e-7"), (123456.789, "123456.789"), (0.000001, "0.000001"), (-1.5e300, "-1.5e+300"), (0.1, "0.1"), (100.0, "100")] {
        assert_eq!(js_number(f), s);
    }
}

#[test]
fn library_is_revalidated_on_read() {
    let mut items = vec![];
    for i in 0..30 { items.push(json!({ "id": format!("id{i}"), "name": format!("Style {i}"), "style": { "v": 1, "text": "#fff" } })); }
    items[0]["style"] = json!({ "v": 2 });
    items[1]["name"] = json!(5);
    items[2]["name"] = json!("x".repeat(60));
    items[3]["id"] = json!("y".repeat(80));
    let raw = json!({ "v": 1, "items": items }).to_string();
    let lib = read_library(&raw);
    assert_eq!(lib.len(), 22, "first 24 read, two invalid dropped");
    assert_eq!(lib[0].name.len(), 40);
    assert_eq!(lib[1].id.len(), 64);
    let back = read_library(&write_library(&lib));
    assert_eq!(back, lib);
    assert!(read_library("not json").is_empty());
    assert!(read_library(r#"{"items":5}"#).is_empty());
    assert_eq!(label_of(&json!({ "v": 1, "text": "#fff" }), &lib).as_deref(), Some(lib[0].name.as_str()));
    assert_eq!(label_of(&json!({ "v": 1, "text": "#000" }), &lib).as_deref(), Some("Custom"));
}
