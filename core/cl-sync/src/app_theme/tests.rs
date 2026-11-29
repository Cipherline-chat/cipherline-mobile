//! Parity against DESKTOP: every expectation comes from `test-vectors/app-themes-desktop.json`, produced by running
//! desktop's own TypeScript (origin/staging) through `test-vectors/app-themes-desktop.gen.ts`.
//!
//! 2026-11-26 (agent/theme-preview-free-colors): the readability guard is gone (desktop 7a3af7486, "custom themes use
//! your colours exactly as picked"). The committed fixture was generated BEFORE that commit, so every expectation that
//! went through the guard (normalised defs, derived custom themes, codes, links) is stale. Those tests are
//! `#[ignore]`d ("STALE_FIXTURE") until the fixture is regenerated from desktop origin/staging >= 7a3af7486 (the
//! generator is already updated: no `adjustments`, no `auditTheme`); then drop the ignores. The behaviour itself is
//! pinned fixture-free by `picks_are_used_exactly_*` below.
use serde_json::Value;

use super::library::*;
use super::link::*;
use super::*;

fn fx() -> &'static Value {
    static F: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let p = format!("{}/../../test-vectors/app-themes-desktop.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(p).expect("fixture")).expect("json")
    })
}

fn s(v: &Value) -> &str { v.as_str().unwrap_or_else(|| panic!("not a string: {v}")) }

fn check_theme(t: &Theme, want: &Value, ctx: &str) {
    for (i, tok) in PALETTE_TOKENS.iter().enumerate() { assert_eq!(t.palette[i], s(&want["palette"][tok]), "{ctx}: palette {tok}"); }
    for (i, tok) in ALPHA_TOKENS.iter().enumerate() { assert_eq!(t.alpha[i], s(&want["alpha"][tok]), "{ctx}: alpha {tok}"); }
    for (i, tok) in EFFECT_TOKENS.iter().enumerate() { assert_eq!(t.effects[i], s(&want["effects"][tok]), "{ctx}: effect {tok}"); }
    for i in 0..3 { assert_eq!(t.boot_gradient[i], s(&want["boot"]["gradient"][i]), "{ctx}: boot {i}"); }
    assert_eq!(t.name_min_contrast, want["nameMinContrast"].as_f64().unwrap(), "{ctx}: nameMinContrast");
    assert_eq!(t.scheme.as_str(), s(&want["scheme"]), "{ctx}: scheme");
    assert_eq!(t.id, s(&want["id"]), "{ctx}: id");
}

fn check_norm(case: &Value, ctx: &str) {
    let r = normalize(&case["input"]);
    if case["ok"].as_bool().unwrap() {
        let n = r.unwrap_or_else(|e| panic!("{ctx}: refused {e:?} for {}", case["input"]));
        assert_eq!(n.def.to_value(), case["def"], "{ctx}: def");
        check_theme(&derive(&n.def, "fx"), &case["theme"], ctx);
    } else {
        assert_eq!(r.map(|_| ()).unwrap_err().code(), s(&case["error"]), "{ctx}: error for {}", case["input"]);
    }
}

fn def_of(v: &Value) -> CustomThemeDef { normalize(v).expect("valid def").def }

#[test]
fn builtins_match_desktop() {
    let b = fx()["builtins"].as_array().unwrap();
    assert_eq!(b.len(), 5);
    for (i, w) in b.iter().enumerate() {
        let t = Theme::from_builtin(&builtins::BUILTINS[i]);
        check_theme(&t, w, THEME_IDS[i]);
        assert_eq!(t.name, s(&w["name"]));
        assert_eq!(t.high_contrast, w["contrast"] == "high");
    }
}

#[test]
fn seeds_match_desktop() {
    assert_eq!(from_base(Scheme::Dark, "My theme").to_value(), fx()["seeds"]["dark"]);
    assert_eq!(from_base(Scheme::Light, "My theme").to_value(), fx()["seeds"]["light"]);
    for (i, w) in fx()["seeds"]["fromThemes"].as_array().unwrap().iter().enumerate() {
        assert_eq!(from_theme_id(THEME_IDS[i], "My theme").to_value(), *w, "{}", THEME_IDS[i]);
    }
}

#[test]
#[ignore = "STALE_FIXTURE: regenerate test-vectors/app-themes-desktop.json from desktop >= 7a3af7486"]
fn presets_codes_links_files_match_desktop() {
    let ps = presets();
    for (p, w) in ps.iter().zip(fx()["presets"].as_array().unwrap()) {
        assert_eq!(p.key, s(&w["key"]));
        assert_eq!(p.blurb, s(&w["blurb"]));
        assert_eq!(p.def.to_value(), w["def"], "{}", p.key);
        check_norm(&w["norm"], p.key);
        assert_eq!(normalize(&p.def.to_value()).unwrap().def, p.def, "{}: a preset comes back exactly as written", p.key);
        assert_eq!(encode_share_code(&p.def), s(&w["code"]), "{} code", p.key);
        assert_eq!(build_link(&p.def), s(&w["link"]), "{} link", p.key);
        assert_eq!(theme_file_json(&p.def), s(&w["file"]), "{} file", p.key);
    }
}

#[test]
#[ignore = "STALE_FIXTURE: regenerate test-vectors/app-themes-desktop.json from desktop >= 7a3af7486"]
fn normalize_corpus_matches_desktop() {
    for (i, c) in fx()["normalize"].as_array().unwrap().iter().enumerate() { check_norm(c, &format!("corpus #{i}")); }
}

#[test]
#[ignore = "STALE_FIXTURE: regenerate test-vectors/app-themes-desktop.json from desktop >= 7a3af7486"]
fn fuzzed_themes_match_desktop_and_keep_the_picks() {
    let f = fx()["fuzz"].as_array().unwrap();
    assert!(f.len() >= 100);
    for (i, c) in f.iter().enumerate() {
        check_norm(c, &format!("fuzz #{i}"));
        let n = normalize(&c["input"]).unwrap();
        // Every given colour comes back exactly (lower-cased), and a stored theme never changes again.
        for (k, v) in c["input"]["colors"].as_object().into_iter().flatten() {
            assert_eq!(n.def.c(k), s(v).to_ascii_lowercase(), "fuzz #{i}: {k} kept as picked");
        }
        assert_eq!(normalize(&n.def.to_value()).unwrap().def, n.def);
    }
}

/// Fixture-free: the owner's rule, desktop 7a3af7486 mirrored. A theme nobody could read (black on black, an accent
/// equal to its label colour, invisible lines) is accepted and kept EXACTLY through every path.
#[test]
fn picks_are_used_exactly_even_when_unreadable() {
    let blackout = serde_json::json!({ "v": 1, "name": "Blackout", "base": "dark", "glow": false, "colors": {
        "bg": "#000000", "panel": "#000000", "surface": "#000000", "text": "#000000", "muted": "#010101",
        "accent": "#000000", "onAccent": "#000000", "danger": "#000000", "border": "#000000" } });
    let whiteout = serde_json::json!({ "v": 1, "name": "Whiteout", "base": "light", "colors": {
        "bg": "#FFFFFF", "panel": "#fefefe", "surface": "#ffffff", "text": "#fffffe", "muted": "#ffffff",
        "accent": "#ffff00", "onAccent": "#ffffff", "danger": "#ffeeee", "border": "#ffffff" } });
    // A dark base with a LIGHT ground (the old guard clamped it dark) and a light base with a dark one.
    let flipped = serde_json::json!({ "v": 1, "base": "dark", "colors": { "bg": "#f0f0f0", "panel": "#ffffff", "surface": "#eeeeee", "text": "#dddddd" } });
    let flipped_light = serde_json::json!({ "v": 1, "base": "light", "colors": { "bg": "#101010", "panel": "#000000", "text": "#111111" } });
    for input in [&blackout, &whiteout, &flipped, &flipped_light] {
        let n = normalize(input).unwrap_or_else(|e| panic!("refused {e:?}: {input}"));
        for (k, v) in input["colors"].as_object().unwrap() {
            assert_eq!(n.def.c(k), s(v).to_ascii_lowercase(), "{k} kept as picked in {input}");
        }
        // Share code, link, file, paste and a re-normalise (sync / restore / stored record) all keep it.
        assert_eq!(decode_share_code(&encode_share_code(&n.def)).unwrap().def, n.def);
        assert_eq!(parse_import(&encode_share_code(&n.def)).unwrap().def, n.def);
        assert_eq!(parse_import(&theme_file_json(&n.def)).unwrap().def, n.def);
        assert_eq!(parse_import(&build_link(&n.def)).unwrap().def, n.def);
        match parse_link(&build_link(&n.def)) { LinkParse::Ok { theme, .. } => assert_eq!(theme.def, n.def), other => panic!("link {other:?}") }
        assert_eq!(normalize(&n.def.to_value()).unwrap().def, n.def);
    }
}

#[test]
fn picks_are_used_exactly_in_the_derived_theme() {
    let def = normalize(&serde_json::json!({ "v": 1, "name": "Low", "base": "dark", "glow": false, "colors": {
        "bg": "#202020", "panel": "#222222", "surface": "#242424", "text": "#2a2a2a", "muted": "#262626",
        "accent": "#232323", "onAccent": "#212121", "danger": "#252525", "border": "#212121" } })).unwrap().def;
    let t = derive(&def, "x");
    // The picks themselves.
    for (tok, k) in [("abyss", "bg"), ("deep", "panel"), ("surface", "surface"), ("text", "text"), ("muted", "muted"), ("lume", "accent"),
                     ("on-lume", "onAccent"), ("danger", "danger"), ("border", "border"), ("bright", "text"), ("code-text", "text")] {
        assert_eq!(t.p(tok), def.c(k), "{tok} = the {k} pick");
    }
    // Tokens derived from the picks: plain aliases / mixes, never contrast-corrected.
    assert_eq!(t.p("lume-text"), def.c("accent"));
    assert_eq!(t.p("lume-ui"), def.c("accent"));
    assert_eq!(t.p("border-strong"), def.c("border"));
    assert_eq!(t.p("danger-text"), def.c("danger"));
    assert_eq!(t.p("faint"), mix_hex(def.c("muted"), def.c("panel"), 0.22));
    let light = normalize(&serde_json::json!({ "v": 1, "base": "light", "colors": { "bg": "#fafafa", "panel": "#ffffff", "accent": "#fdfdfd" } })).unwrap().def;
    assert_eq!(derive(&light, "x").p("lume-deep"), "#fdfdfd", "light: lume-deep is the accent");
    // Positive control: what the person did NOT pick (trust / status / presence / code colours) still stays visible on
    // their grounds, as on desktop. On a #2x2x2x ground Dark's own ok-text passes already, so use a ground it fails on.
    let mid = normalize(&serde_json::json!({ "v": 1, "base": "dark", "colors": { "bg": "#3fb950", "panel": "#3fb950", "surface": "#3fb950" } })).unwrap().def;
    let tm = derive(&mid, "x");
    let base_ok = builtin("dark").palette[PALETTE_TOKENS.iter().position(|p| *p == "ok-text").unwrap()];
    assert!(contrast_ratio(base_ok, "#3fb950") < AA_TEXT, "control: Dark's ok-text fails on this ground");
    assert!(contrast_ratio(tm.p("ok-text"), "#3fb950") >= AA_TEXT, "trust colours are still moved (not picks)");
    assert_eq!(tm.p("abyss"), "#3fb950", "...while the picked ground is untouched");
}

#[test]
fn colour_maths_match_desktop() {
    for c in fx()["nudge"].as_array().unwrap() {
        let bgs: Vec<String> = c["bgs"].as_array().unwrap().iter().map(|b| s(b).to_owned()).collect();
        assert_eq!(nudge_to_contrast(s(&c["hex"]), &bgs, c["min"].as_f64().unwrap()), s(&c["out"]), "nudge {c}");
    }
    for c in fx()["contrast"].as_array().unwrap() {
        assert!((contrast_ratio(s(&c["a"]), s(&c["b"])) - c["ratio"].as_f64().unwrap()).abs() < 1e-12);
    }
    for c in fx()["colors"].as_array().unwrap() {
        assert_eq!(parse_theme_color(&c["in"]), c["out"].as_str().map(String::from), "colour {}", c["in"]);
    }
    for c in fx()["names"].as_array().unwrap() {
        let got = c["in"].as_str().and_then(clean_name);
        assert_eq!(got, c["out"].as_str().map(String::from), "name {}", c["in"]);
    }
    assert_eq!(format_ratio(4.56), "4.5:1");
    assert_eq!(format_ratio(21.0), "21.0:1");
}

#[test]
#[ignore = "STALE_FIXTURE: regenerate test-vectors/app-themes-desktop.json from desktop >= 7a3af7486"]
fn share_codes_and_imports_match_desktop() {
    for c in fx()["codes"].as_array().unwrap() {
        let Some(code) = c["in"].as_str() else { continue };
        match decode_share_code(code) {
            Ok(n) => { assert!(c["ok"].as_bool().unwrap(), "{code} should be refused"); assert_eq!(n.def.to_value(), c["def"]); }
            Err(e) => { assert!(!c["ok"].as_bool().unwrap(), "{code} should decode"); assert_eq!(e.code(), s(&c["error"]), "{code}"); }
        }
    }
    for c in fx()["imports"].as_array().unwrap() {
        let Some(text) = c["in"].as_str() else { continue };
        match parse_import(text) {
            Ok(n) => { assert!(c["ok"].as_bool().unwrap(), "{text}"); assert_eq!(n.def.to_value(), c["def"]); }
            Err(e) => { assert!(!c["ok"].as_bool().unwrap(), "{text}"); assert_eq!(e.code(), s(&c["error"]), "{text}"); }
        }
    }
    // A pasted LINK imports too (desktop importTextOf).
    let link = s(&fx()["presets"][2]["link"]);
    assert_eq!(parse_import(link).unwrap().def.name, "Ocean");
}

#[test]
#[ignore = "STALE_FIXTURE: regenerate test-vectors/app-themes-desktop.json from desktop >= 7a3af7486"]
fn links_match_desktop() {
    for c in fx()["links"].as_array().unwrap() {
        let Some(u) = c["in"].as_str() else { continue };
        assert_eq!(is_theme_link_url(u), c["isLink"].as_bool().unwrap(), "isLink {u}");
        assert_eq!(code_from_link(u), c["code"].as_str().map(String::from), "code {u}");
        let kind = match parse_link(u) {
            LinkParse::None => "none",
            LinkParse::Invalid => "invalid",
            LinkParse::Ok { theme, .. } => { assert_eq!(theme.def.to_value(), c["def"]); "ok" }
        };
        assert_eq!(kind, s(&c["kind"]), "kind {u}");
    }
    for c in fx()["deepLinks"].as_array().unwrap() {
        assert_eq!(code_from_deep_link(s(&c["in"])), c["code"].as_str().map(String::from), "deep {}", c["in"]);
    }
    for c in fx()["labels"].as_array().unwrap() { assert_eq!(label_links(s(&c["in"])), s(&c["out"])); }
    let ocean = def_of(&fx()["presets"][2]["def"]);
    for c in fx()["shareMessages"].as_array().unwrap() { assert_eq!(share_message(&ocean, s(&c["note"])), s(&c["out"])); }
    for c in fx()["sameLook"].as_array().unwrap() {
        let (a, b) = (def_of(&c["a"]), CustomThemeDef { name: "x".into(), ..def_of(&c["b"]) });
        // `b` may differ only in case (desktop compares case-insensitively); build it raw to keep that case.
        let raw_b = CustomThemeDef { colors: KNOBS.map(|k| s(&c["b"]["colors"][k]).to_owned()), glow: c["b"]["glow"].as_bool().unwrap(), ..b };
        assert_eq!(same_look(&a, &raw_b), c["same"].as_bool().unwrap());
    }
    assert_eq!(build_deep_link(&encode_share_code(&ocean)).unwrap(), format!("cipherline://theme#{}", encode_share_code(&ocean)));
    assert!(build_deep_link("clth1.").is_none());
}

#[test]
fn hostile_inputs_never_panic_and_are_bounded() {
    let long = format!("https://cipherline.chat/theme#clth1.{}", "A".repeat(200_000));
    assert_eq!(parse_link(&long), LinkParse::Invalid);
    assert!(decode_share_code(&"clth1.".repeat(10_000)).is_err());
    for junk in ["", "{", "{}", "clth1.%%%", "https://cipherline.chat/theme#%", "\u{0}", "{\"v\":1,\"base\":\"dark\",\"colors\":{\"bg\":\"#\"}}"] {
        let _ = parse_import(junk);
        let _ = parse_link(junk);
        let _ = code_from_deep_link(junk);
        let _ = label_links(junk);
    }
    // A theme can never carry CSS, a URL or an image.
    for evil in ["url(https://x.example/a.png)", "var(--x)", "expression(alert(1))", "#fff;background:url(x)", "rgb(1,2,3) url(x)"] {
        let v = serde_json::json!({ "v": 1, "base": "dark", "colors": { "bg": evil } });
        assert_eq!(normalize(&v).unwrap_err(), ThemeError::BadColour, "{evil}");
    }
}

#[test]
fn library_meta_sync_match_desktop() {
    const NOW: f64 = 1_800_000_000_000.0;
    let st = |v: &Value| -> ThemeState {
        ThemeState {
            items: v["items"].as_array().unwrap().iter().map(|i| SyncItem { id: s(&i["id"]).into(), def: def_of(&i["def"]), created: i["created"].as_f64().unwrap(), at: i["at"].as_f64().unwrap() }).collect(),
            tombstones: v["tombstones"].as_object().unwrap().iter().map(|(k, t)| (k.clone(), t.as_f64().unwrap())).collect(),
        }
    };
    let same = |a: &ThemeState, w: &Value, ctx: &str| {
        let b = st(w);
        assert_eq!(a.items.iter().map(|i| (&i.id, i.created, i.at, i.def.to_value())).collect::<Vec<_>>(), b.items.iter().map(|i| (&i.id, i.created, i.at, i.def.to_value())).collect::<Vec<_>>(), "{ctx}: items");
        let mut x = a.tombstones.clone(); x.sort_by(|p, q| p.0.cmp(&q.0));
        let mut y = b.tombstones.clone(); y.sort_by(|p, q| p.0.cmp(&q.0));
        assert_eq!(x, y, "{ctx}: tombstones");
    };
    for (i, c) in fx()["merge"].as_array().unwrap().iter().enumerate() {
        same(&merge(&st(&c["a"]), &st(&c["b"]), NOW), &c["out"], &format!("merge #{i}"));
    }
    let many = ThemeState { items: (0..30).map(|i| SyncItem { id: format!("m{i}"), def: { let mut d = def_of(&fx()["presets"][2]["def"]); d.name = format!("M{i}"); d }, created: i as f64, at: 100.0 + i as f64 }).collect(), tombstones: vec![] };
    same(&merge(&many, &ThemeState::default(), NOW), &fx()["mergeCap"], "cap");
    for (i, c) in fx()["payloads"].as_array().unwrap().iter().enumerate() {
        let text = s(&c["in"]);
        let text = if let Some(n) = text.strip_prefix("x*") { "x".repeat(n.parse().unwrap()) } else { text.to_owned() };
        match parse_payload(&text, NOW) {
            Ok(state) => { assert!(c["ok"].as_bool().unwrap(), "payload #{i} should be refused"); same(&state, &c["state"], &format!("payload #{i}")); }
            Err(e) => { assert!(!c["ok"].as_bool().unwrap(), "payload #{i}: {e}"); assert_eq!(e, s(&c["error"]), "payload #{i}"); }
        }
    }
    // Payload: desktop's JSON (numbers, shape). The fixture's defs were not normalised, so compare as values;
    // this build always writes normalised defs (key order v, name, base, colors, glow).
    let a = st(&fx()["merge"][0]["a"]);
    let ours: Value = serde_json::from_str(&build_payload(&a, NOW)).unwrap();
    let desk: Value = serde_json::from_str(s(&fx()["buildPayload"])).unwrap();
    assert_eq!(ours, desk);
    assert!(build_payload(&a, NOW).contains(r##""theme":{"v":1,"name":"Alpha","base":"dark","colors":{"bg":"#06141f""##));

    let lib = &fx()["library"];
    let parsed = parse_library(Some(s(&lib["serialized"])));
    assert_eq!(serialize_library(&parsed), s(&lib["serialized"]));
    let ids = |v: &Value| v.as_array().unwrap().iter().map(|x| s(&x["id"]).to_owned()).collect::<Vec<_>>();
    assert_eq!(parsed.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), ids(&lib["parsed"]));
    let hostile_raw = serde_json::json!({ "v": 1, "items": [
        { "id": "l1", "v": 1, "name": "Ocean", "base": "dark", "glow": true },
        { "id": "l1", "v": 1, "name": "Forest", "base": "dark" },
        { "id": "../x", "v": 1, "name": "Forest", "base": "dark" },
        { "id": "l3", "v": 1, "base": "dark", "colors": { "bg": "url(x)" } }, "str", null ] });
    assert_eq!(parse_library(Some(&hostile_raw.to_string())).iter().map(|t| t.id.clone()).collect::<Vec<_>>(), ids(&lib["hostile"]));
    assert!(parse_library(Some("garbage")).is_empty());

    let m = &fx()["meta"];
    let meta_raw = r#"{"v":1,"stamps":{"l1":{"created":5,"at":9},"bad":{"created":"x","at":1}},"tombstones":{"gone":7,"l2":1}}"#;
    let meta = parse_meta(Some(meta_raw), NOW);
    assert_eq!(serialize_meta(&meta), s(&m["serialized"]));
    same(&build_local_state(&parsed, &meta), &m["local"], "local");
    let ser = |x: &ThemeMeta| serde_json::from_str::<Value>(&serialize_meta(x)).unwrap();
    let want = |w: &Value| serde_json::json!({ "v": 1, "stamps": w["stamps"], "tombstones": w["tombstones"] });
    assert_eq!(ser(&stamp_edit(&meta, EditKind::Create, "l9", NOW)), want(&m["stampCreate"]));
    let ahead = ThemeMeta { stamps: vec![("l1".into(), (5.0, NOW + 10.0))], tombstones: vec![] };
    assert_eq!(ser(&stamp_edit(&ahead, EditKind::Edit, "l1", NOW)), want(&m["stampEditBehind"]));
    assert_eq!(ser(&stamp_edit(&meta, EditKind::Remove, "l1", NOW)), want(&m["stampRemove"]));
    same(&restamp_all(&build_local_state(&parsed, &meta), NOW), &m["restamp"], "restamp");
}

#[test]
fn active_mirror_round_trips_and_rejects_junk() {
    let ocean = def_of(&fx()["presets"][2]["def"]);
    for a in [ActiveTheme::Builtin("light".into()), ActiveTheme::Builtin("system".into()), ActiveTheme::Custom { id: "abc-1".into(), snapshot: Some(ocean.clone()) }] {
        assert_eq!(parse_active(Some(&serialize_active(&a))), Some(a));
    }
    assert_eq!(parse_active(Some(r#"{"kind":"builtin","id":"neon"}"#)), None);
    assert_eq!(parse_active(Some(r#"{"kind":"custom","id":"../x","snapshot":null}"#)), None);
    assert_eq!(parse_active(Some(r#"{"kind":"custom","id":"ok","snapshot":{"v":9}}"#)), Some(ActiveTheme::Custom { id: "ok".into(), snapshot: None }));
    assert_eq!(parse_active(Some(&"x".repeat(5000))), None);
    assert_eq!(parse_active(None), None);
}

#[test]
fn preferences_and_names() {
    assert_eq!(theme_id_for_preference("system", true, false), "dark");
    assert_eq!(theme_id_for_preference("system", false, false), "light");
    assert_eq!(theme_id_for_preference("system", true, true), "hc-dark");
    assert_eq!(theme_id_for_preference("system", false, true), "hc-light");
    assert_eq!(theme_id_for_preference("midnight", false, true), "midnight");
    assert_eq!(theme_id_for_preference("neon", false, false), "dark");
    assert_eq!(unique_name("Ocean", &["ocean".into(), "Ocean 2".into()]), "Ocean 3");
    assert_eq!(unique_name("  ", &[]), "My theme");
    assert_eq!(safe_file_name("Ocean Blue!"), "Ocean-Blue.cipherline-theme.json");
    assert_eq!(safe_file_name("😀"), "theme.cipherline-theme.json");
}
