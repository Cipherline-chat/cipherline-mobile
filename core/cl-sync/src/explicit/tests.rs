//! Shared logic, vectors taken from the desktop's tests (`sharedAssets.test.ts`, `label.test.ts`, `settings.test.ts`,
//! `mediaRule.test.ts`, `useExplicitVerdict`), so both phones behave exactly like desktop.
use super::*;
use serde_json::json;

fn s(porn: f32, hentai: f32, sexy: f32) -> Scores {
    let neutral = (1.0 - porn - hentai - sexy).max(0.0);
    Scores { drawing: 0.0, hentai, neutral, porn, sexy }
}

#[test]
fn cut_offs_are_the_owners() {
    assert_eq!((SHARED_ASSET_THRESHOLD, LABEL_EXPLICIT_THRESHOLD, LABEL_SUGGESTIVE_THRESHOLD), (0.6, 0.45, 0.7));
}

#[test]
fn label_boundaries() {
    // 'explicit' at Porn+Hentai >= 0.45 exactly; just below is not.
    assert_eq!(label_for(Some(s(0.45, 0.0, 0.0))), Some(Label::Explicit));
    assert_eq!(label_for(Some(s(0.30, 0.15, 0.0))), Some(Label::Explicit));
    assert_eq!(label_for(Some(s(0.449, 0.0, 0.0))), None);
    // 'suggestive' at Porn+Hentai+Sexy >= 0.7 when below the explicit bar.
    assert_eq!(label_for(Some(s(0.2, 0.0, 0.5))), Some(Label::Suggestive));
    assert_eq!(label_for(Some(s(0.0, 0.0, 0.7))), Some(Label::Suggestive));
    assert_eq!(label_for(Some(s(0.0, 0.0, 0.699))), None);
    // explicit wins over suggestive.
    assert_eq!(label_for(Some(s(0.5, 0.0, 0.5))), Some(Label::Explicit));
    // no verdict = no label (fail open).
    assert_eq!(label_for(None), None);
}

#[test]
fn shared_refusal_is_porn_and_hentai_only_at_0_6() {
    assert!(shared_refused(Some(s(0.6, 0.0, 0.0))));
    assert!(shared_refused(Some(s(0.3, 0.3, 0.0))));
    assert!(!shared_refused(Some(s(0.599, 0.0, 0.0))));
    // Suggestive stays allowed, however much Sexy.
    assert!(!shared_refused(Some(s(0.1, 0.0, 0.9))));
    assert!(!shared_refused(None));
}

#[test]
fn worst_frame_matches_desktop() {
    assert_eq!(worst_frame(&[]), None);
    // The frame with the highest Porn+Hentai is kept; Sexy is raised to the highest Sexy seen, capped so the sum stays <= 1.
    let a = s(0.1, 0.0, 0.8);
    let b = s(0.5, 0.0, 0.1);
    let w = worst_frame(&[a, b]).unwrap();
    assert_eq!((w.porn, w.hentai), (0.5, 0.0));
    assert!((w.sexy - 0.5).abs() < 1e-6, "{}", w.sexy); // min(0.8, 1 - 0.5)
    // One frame crossing a bar labels the whole file.
    assert_eq!(label_for(worst_frame(&[s(0.0, 0.0, 0.0), s(0.46, 0.0, 0.0), s(0.0, 0.0, 0.0)])), Some(Label::Explicit));
    assert!(shared_refused(worst_frame(&[s(0.0, 0.0, 0.0), s(0.0, 0.0, 0.0), s(0.61, 0.0, 0.0)])));
}

#[test]
fn scores_validation_matches_scores_from_array() {
    assert!(Scores::from_array(&[0.2, 0.2, 0.2, 0.2, 0.2]).is_some());
    assert!(Scores::from_array(&[0.2, 0.2, 0.2, 0.2]).is_none());
    assert!(Scores::from_array(&[0.2, 0.2, f32::NAN, 0.2, 0.2]).is_none());
    assert!(Scores::from_array(&[0.2, 0.2, 1.1, 0.2, 0.2]).is_none());
    assert_eq!(Scores::from_array(&[-0.0005, 0.0, 1.0005, 0.0, 0.0]).unwrap().neutral, 1.0);
}

#[test]
fn label_wire_parse_and_serialize() {
    // Desktop explicitLabelOf: only the two known strings; everything else is no label.
    assert_eq!(label_of(&json!({"type":"attachment","explicit":"explicit"})), Some(Label::Explicit));
    assert_eq!(label_of(&json!({"type":"klipy_gif","explicit":"suggestive"})), Some(Label::Suggestive));
    for bad in [json!({"explicit":"EXPLICIT"}), json!({"explicit":"nsfw"}), json!({"explicit":1}), json!({"explicit":true}), json!({}), json!(null), json!([1]), json!("explicit")] {
        assert_eq!(label_of(&bad), None, "{bad}");
    }
    assert_eq!(label_of_json("{\"type\":\"attachment\",\"explicit\":\"explicit\"}"), Some(Label::Explicit));
    assert_eq!(label_of_json("not json"), None);
    // Set only on the three media variants; a sticker is a text message WITH a sticker object.
    let mut att = json!({"type":"attachment","filename":"a.png"});
    set_label(&mut att, Some(Label::Explicit));
    assert_eq!(att["explicit"], "explicit");
    set_label(&mut att, None);
    assert!(att.get("explicit").is_none());
    let mut gif = json!({"type":"klipy_gif","slug":"x"});
    set_label(&mut gif, Some(Label::Suggestive));
    assert_eq!(gif["explicit"], "suggestive");
    let mut sticker = json!({"type":"text","text":"[Sticker: wave]","sticker":{"source":"personal","id":"abc"}});
    set_label(&mut sticker, Some(Label::Explicit));
    assert_eq!(sticker["explicit"], "explicit");
    let mut text = json!({"type":"text","text":"hi"});
    set_label(&mut text, Some(Label::Explicit));
    assert!(text.get("explicit").is_none());
    // Interop: the exact JSON shape desktop writes round-trips.
    let desktop = r#"{"type":"attachment","attachment_id":"a","filename":"x.jpg","mime":"image/jpeg","explicit":"suggestive"}"#;
    assert_eq!(label_of_json(desktop), Some(Label::Suggestive));
}

#[test]
fn settings_defaults_and_migration() {
    // No record = the D3a baseline.
    assert_eq!(parse_settings(None), Settings { mode: Mode::Everywhere, level: Level::Strict, action: Action::Blur, blur_profile_images: true });
    // A record from before Blur/Block keeps its choices and reads as Blur.
    assert_eq!(parse_settings(Some(r#"{"mode":"servers","blurProfileImages":false,"level":"standard"}"#)),
        Settings { mode: Mode::Servers, level: Level::Standard, action: Action::Blur, blur_profile_images: false });
    // Each bad field falls back on its own.
    assert_eq!(parse_settings(Some(r#"{"mode":"sometimes","level":"strict","action":"hide"}"#)), DEFAULT_SETTINGS);
    assert_eq!(parse_settings(Some(r#"{"mode":"off","action":"block"}"#)).action, Action::Block);
    assert_eq!(parse_settings(Some("garbage")), DEFAULT_SETTINGS);
    assert_eq!(parse_settings(Some("[1,2]")), DEFAULT_SETTINGS);
    // Round trip through the desktop JSON shape.
    let x = Settings { mode: Mode::Off, level: Level::Standard, action: Action::Block, blur_profile_images: true };
    assert_eq!(parse_settings(Some(&settings_json(&x))), x);
    let v: Value = serde_json::from_str(&settings_json(&x)).unwrap();
    assert_eq!(v, json!({"mode":"off","blurProfileImages":true,"level":"standard","action":"block"}));
}

#[test]
fn server_rule_matches_explicit_action_for() {
    let ch = Some("C1");
    assert_eq!(server_action_for(None, ch), None);
    assert_eq!(server_action_for(Some(&json!({"explicit_blur":"off"})), ch), None);
    assert_eq!(server_action_for(Some(&json!({"explicit_blur":"required"})), ch), Some(ServerAction::Blur));
    assert_eq!(server_action_for(Some(&json!({"explicit_blur":"required","explicit_action":"block"})), ch), Some(ServerAction::Block));
    // An unknown action reads as the milder Blur, never a guess toward hiding.
    assert_eq!(server_action_for(Some(&json!({"explicit_blur":"required","explicit_action":"nuke"})), ch), Some(ServerAction::Blur));
    // Scopes (case-insensitive ids); an unknown channel is covered only by "all" / exclude.
    let inc = json!({"explicit_blur":"required","scope":{"channels":"include","channel_ids":["c1"]}});
    assert_eq!(server_action_for(Some(&inc), ch), Some(ServerAction::Blur));
    assert_eq!(server_action_for(Some(&inc), Some("c2")), None);
    assert_eq!(server_action_for(Some(&inc), None), None);
    let exc = json!({"explicit_blur":"required","explicit_action":"block","scope":{"channels":"exclude","channel_ids":["c1"]}});
    assert_eq!(server_action_for(Some(&exc), ch), None);
    assert_eq!(server_action_for(Some(&exc), Some("c2")), Some(ServerAction::Block));
    assert_eq!(server_action_for(Some(&exc), None), Some(ServerAction::Block));
    assert_eq!(server_action_for(Some(&json!({"explicit_blur":"required","scope":{"channels":"all"}})), None), Some(ServerAction::Blur));
    // Unreadable scope = no ask.
    assert_eq!(server_action_for(Some(&json!({"explicit_blur":"required","scope":"everything"})), ch), None);
    assert_eq!(server_action_for(Some(&json!({"explicit_blur":"required","scope":{"channels":"some"}})), ch), None);
    assert_eq!(server_action_for(Some(&json!(["explicit_blur"])), ch), None);
    assert!(send_blocked(Some(ServerAction::Block)) && !send_blocked(Some(ServerAction::Blur)) && !send_blocked(None));
}

/// The full viewer matrix: label x mode x level x action x scope x server ask. Expected values computed by an independent
/// transcription of desktop `useExplicitVerdict` (written out longhand below, not by calling `view_for`).
#[test]
fn viewer_decision_matrix() {
    let labels = [None, Some(Label::Suggestive), Some(Label::Explicit)];
    let modes = [Mode::Off, Mode::Servers, Mode::Everywhere];
    let levels = [Level::Standard, Level::Strict];
    let actions = [Action::Blur, Action::Block];
    let scopes = [Scope::Dm, Scope::Server];
    let servers = [None, Some(ServerAction::Blur), Some(ServerAction::Block)];
    let mut n = 0;
    for l in labels { for m in modes { for lv in levels { for a in actions { for sc in scopes { for sv in servers {
        let st = Settings { mode: m, level: lv, action: a, blur_profile_images: true };
        let counts_at_level = match l { None => false, Some(Label::Explicit) => true, Some(Label::Suggestive) => lv == Level::Strict };
        let personal = m == Mode::Everywhere || (m == Mode::Servers && sc == Scope::Server);
        let forced = sc == Scope::Server && sv.is_some();
        let want = if !counts_at_level || !(personal || forced) {
            View::Show
        } else if (personal && a == Action::Block) || (forced && sv == Some(ServerAction::Block)) {
            View::Block
        } else {
            View::Blur
        };
        assert_eq!(view_for(l, &st, sc, sv), want, "label {l:?} mode {m:?} level {lv:?} action {a:?} scope {sc:?} server {sv:?}");
        n += 1;
    } } } } } }
    assert_eq!(n, 3 * 3 * 2 * 2 * 2 * 3);
    // Spot checks in words.
    let d = DEFAULT_SETTINGS;
    assert_eq!(view_for(None, &d, Scope::Server, Some(ServerAction::Block)), View::Show, "unlabelled media from older clients is shown normally");
    assert_eq!(view_for(Some(Label::Suggestive), &d, Scope::Dm, None), View::Blur, "default = Strict + Everywhere + Blur");
    let off = Settings { mode: Mode::Off, ..d };
    assert_eq!(view_for(Some(Label::Explicit), &off, Scope::Dm, None), View::Show);
    assert_eq!(view_for(Some(Label::Explicit), &off, Scope::Server, Some(ServerAction::Blur)), View::Blur, "a server rule applies even when the viewer is off");
    assert_eq!(view_for(Some(Label::Explicit), &d, Scope::Server, Some(ServerAction::Block)), View::Block, "stricter wins");
    let std_block = Settings { level: Level::Standard, action: Action::Block, ..d };
    assert_eq!(view_for(Some(Label::Suggestive), &std_block, Scope::Server, Some(ServerAction::Block)), View::Show, "Standard does not count suggestive, even under a server rule");
    // A DM never takes a server's rule.
    assert_eq!(view_for(Some(Label::Explicit), &off, Scope::Dm, Some(ServerAction::Block)), View::Show);
}

#[test]
fn viewer_paths_never_load_the_model() {
    // Everything a viewer uses: parse a label, read settings, read the rule, decide. None of it may load the weights.
    let before = model::load_count();
    for c in [json!({"type":"attachment","explicit":"explicit"}), json!({"type":"klipy_gif"}), json!({"type":"text","sticker":{}, "explicit":"suggestive"})] {
        let l = label_of(&c);
        for sc in [Scope::Dm, Scope::Server] {
            let _ = view_for(l, &parse_settings(None), sc, server_action_for(Some(&json!({"explicit_blur":"required"})), Some("c")));
        }
    }
    let _ = label_of_json("{}");
    assert_eq!(model::load_count(), before, "a viewer path loaded the model");
}

#[test]
fn copy_is_desktops_word_for_word() {
    assert_eq!(copy::asset_refusal(&["cat.png".into()], "emoji"), "\"cat.png\" looks explicit, so it was not added. A custom emoji is shown to everyone who sees it.");
    assert_eq!(copy::asset_refusal(&[], "sticker"), "This picture looks explicit, so it was not added. A custom sticker is shown to everyone who sees it.");
    assert_eq!(copy::asset_refusal(&["a".into(), "b".into()], "emoji or sticker"), "\"a\", \"b\" look explicit, so they were not added. A custom emoji or sticker is shown to everyone who sees it.");
    let six: Vec<String> = (1..=6).map(|i| format!("f{i}")).collect();
    assert_eq!(copy::asset_refusal(&six, "emoji"), "\"f1\", \"f2\", \"f3\", \"f4\" and 2 more look explicit, so they were not added. A custom emoji is shown to everyone who sees it.");
    assert_eq!(copy::blocked_upload(&["a.jpg".into()]), "\"a.jpg\" can't be sent here: this server doesn't allow explicit images. Your message is still here.");
    assert_eq!(copy::blocked_upload(&["a".into(), "b".into()]), "\"a\" and \"b\" can't be sent here: this server doesn't allow explicit images. Your message is still here.");
    assert_eq!(copy::blocked_upload(&["a".into(), "b".into(), "c".into()]), "3 pictures can't be sent here: this server doesn't allow explicit images. Your message is still here.");
    assert_eq!(copy::blocked_upload(&["That GIF".into()]), "\"That GIF\" can't be sent here: this server doesn't allow explicit images. Your message is still here.");
}

#[test]
fn checkable_mimes_match_is_checkable_image() {
    for m in ["image/png", "image/jpeg", "image/jpg", "IMAGE/WEBP", "image/gif", "image/avif", "image/bmp"] { assert!(is_checkable_mime(m), "{m}"); }
    for m in ["video/mp4", "image/heic", "image/svg+xml", "application/pdf", ""] { assert!(!is_checkable_mime(m), "{m}"); }
}

/// One real inference end to end through decode -> stretch -> model (a generated picture; no image from anyone).
#[test]
fn classify_a_generated_picture_end_to_end() {
    // A flat mid-grey PNG: the model calls it Neutral / Drawing, never explicit.
    let mut png_bytes = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png_bytes, 64, 48);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().unwrap();
        w.write_image_data(&vec![128u8; 64 * 48 * 3]).unwrap();
    }
    let before = model::load_count();
    let sc = classify(&png_bytes).expect("scored");
    assert!(model::load_count() >= before, "the sender path may load the model");
    let sum: f32 = sc.as_array().iter().sum();
    assert!((sum - 1.0).abs() < 1e-3, "softmax sums to 1: {sum}");
    assert_eq!(label_for(Some(sc)), None, "{sc:?}");
    assert!(!shared_refused(Some(sc)));
    assert!(classify(b"definitely not a picture").is_none(), "unreadable = no verdict (fail open)");
}
