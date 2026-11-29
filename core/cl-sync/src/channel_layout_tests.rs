//! Ported from desktop `channelTree.test.ts` (same "Maker Collective" fixtures),
//! `categoryDelete.test.ts`, `channelRefs.subcategories.test.ts` and the API's
//! `dto/channel-layout.dto.spec.ts` / `divider-label.dto.spec.ts` rule cases.
use super::*;
use crate::servers::{Category, Channel, ServerLayout};

fn e(id: &str, parent: Option<&str>, pos: i64) -> Entry { Entry { id: id.into(), parent: parent.map(Into::into), position: pos } }

/// The concept's "Maker Collective" list.
fn concept() -> ChannelTree {
    build_tree(
        &[e("welcome", None, 1000), e("general", None, 3000), e("crafting", Some("CRAFT"), 1000), e("joinery", Some("WOOD"), 1000),
          e("finishes", Some("WOOD"), 2000), e("print", Some("PRINT"), 1000), e("build", Some("EVENTS"), 1000), e("offtopic", Some("EVENTS"), 3000)],
        &[e("EVENTS", None, 2000), e("CRAFT", None, 1000), e("WOOD", Some("CRAFT"), 2000), e("PRINT", Some("CRAFT"), 3000)],
        &[e("COMMUNITY", None, 2000), e("line", Some("CRAFT"), 9000), e("dots", Some("EVENTS"), 2000)],
    )
}
fn ids(v: &[Node]) -> Vec<&str> { v.iter().map(|n| n.id.as_str()).collect() }
fn tops() -> HashSet<String> { ["CRAFT", "EVENTS"].iter().map(|s| s.to_string()).collect() }
fn label_style(id: &str) -> bool { !matches!(id, "line" | "dots") }

// ── buildChannelTree ──

#[test]
fn nests_sub_categories_one_level_and_orders_every_container() {
    let t = concept();
    assert_eq!(ids(&t.top), ["welcome", "COMMUNITY", "general"]);
    assert_eq!(t.categories.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["CRAFT", "EVENTS"]);
    let craft = &t.categories[0];
    assert_eq!(ids(&craft.items), ["crafting", "WOOD", "PRINT", "line"]);
    assert_eq!(craft.items[1].kind, Kind::Subcategory);
    assert_eq!(ids(&craft.items[1].items), ["joinery", "finishes"]);
    assert_eq!(channels_in(&craft.items), ["crafting", "joinery", "finishes", "print"]);
}

#[test]
fn orphan_or_nested_sub_category_is_drawn_top_level() {
    let t = build_tree(&[e("x", Some("ORPHAN"), 1000)], &[e("ORPHAN", Some("GONE"), 500), e("A", None, 1000), e("B", Some("A"), 2000), e("C", Some("B"), 3000)], &[]);
    assert_eq!(t.categories.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ORPHAN", "A", "C"]);
    assert_eq!(ids(&t.categories[0].items), ["x"]);
}

#[test]
fn item_with_a_missing_container_falls_back_to_the_top() {
    let t = build_tree(&[e("lost", Some("NOPE"), 1000)], &[], &[e("d", Some("NOPE"), 2000)]);
    assert_eq!(ids(&t.top), ["lost", "d"]);
}

#[test]
fn ties_break_like_the_server() {
    let t = build_tree(&[e("c", Some("A"), 1000)], &[e("A", None, 1000), e("S", Some("A"), 1000)], &[e("d", Some("A"), 1000)]);
    assert_eq!(t.categories[0].items.iter().map(|n| n.kind).collect::<Vec<_>>(), [Kind::Channel, Kind::Subcategory, Kind::Divider]);
    assert_eq!(compare_layout_items((Kind::Channel, "b", 5), (Kind::Channel, "a", 5)), std::cmp::Ordering::Greater);
}

#[test]
fn item_keys_round_trip() {
    for k in [Kind::Channel, Kind::Divider, Kind::Subcategory] { assert_eq!(parse_item_key(&item_key(k, "x")), Some((k, "x"))); }
    assert_eq!(parse_item_key("cat:x"), None);
}

// ── dividerVisibility ──

#[test]
fn labelled_divider_shows_only_over_a_visible_section() {
    let t = build_tree(&[e("a", None, 1000)], &[], &[e("L1", None, 2000), e("L0", None, 500)]);
    let (shown, _) = divider_visibility(&t, &|_| true, false);
    assert!(shown.contains("L0"));
    assert!(!shown.contains("L1"));
}

#[test]
fn line_dots_space_show_when_either_side_is_visible() {
    let (shown, _) = divider_visibility(&concept(), &label_style, false);
    assert!(shown.contains("line") && shown.contains("dots"));
    let empty = build_tree(&[], &[e("A", None, 1000)], &[e("only", Some("A"), 1000)]);
    assert!(divider_visibility(&empty, &|_| false, false).0.is_empty());
}

#[test]
fn hidden_section_hides_its_divider_and_managers_see_it_faded() {
    let t = build_tree(&[e("pub", None, 1000)], &[], &[e("STAFF ONLY", None, 2000)]);
    assert!(!divider_visibility(&t, &|_| true, false).0.contains("STAFF ONLY"));
    let (shown, faded) = divider_visibility(&t, &|_| true, true);
    assert!(shown.contains("STAFF ONLY") && faded.contains("STAFF ONLY"));
}

#[test]
fn a_visible_sub_category_counts_as_content_and_walks_inside_subs() {
    let t = build_tree(&[], &[e("A", None, 1000), e("S", Some("A"), 2000)], &[e("L", Some("A"), 1000)]);
    assert!(divider_visibility(&t, &|_| true, false).0.contains("L"));
    let t = build_tree(&[e("j", Some("S"), 2000)], &[e("A", None, 1000), e("S", Some("A"), 1000)], &[e("in", Some("S"), 1000)]);
    assert!(divider_visibility(&t, &|_| true, false).0.contains("in"));
}

// ── planLayoutDrop ──

#[test]
fn reorders_within_a_container() {
    let p = plan_layout_drop(&layout_order(&concept()), "ch:general", "ch:welcome", false, &tops()).unwrap();
    assert_eq!(p.order[TOP], ["ch:general", "ch:welcome", "div:COMMUNITY"]);
    assert_eq!(p.changed, [TOP]);
}

#[test]
fn drops_a_divider_into_a_sub_category_start_on_the_top_half() {
    let p = plan_layout_drop(&layout_order(&concept()), "div:COMMUNITY", "sub:WOOD", false, &tops()).unwrap();
    assert_eq!(p.order["WOOD"], ["div:COMMUNITY", "ch:joinery", "ch:finishes"]);
    assert_eq!(p.order[TOP], ["ch:welcome", "ch:general"]);
    let mut c = p.changed.clone();
    c.sort();
    assert_eq!(c, [TOP, "WOOD"]);
}

#[test]
fn drops_next_to_an_item_of_another_container_honouring_the_half() {
    let s = layout_order(&concept());
    assert_eq!(plan_layout_drop(&s, "ch:welcome", "ch:joinery", true, &tops()).unwrap().order["WOOD"], ["ch:joinery", "ch:welcome", "ch:finishes"]);
    assert_eq!(plan_layout_drop(&s, "ch:welcome", "ch:joinery", false, &tops()).unwrap().order["WOOD"], ["ch:welcome", "ch:joinery", "ch:finishes"]);
}

#[test]
fn end_sentinel_and_category_sections_land_at_the_end() {
    let s = layout_order(&concept());
    assert_eq!(plan_layout_drop(&s, "ch:joinery", END_TOP, true, &tops()).unwrap().order[TOP], ["ch:welcome", "div:COMMUNITY", "ch:general", "ch:joinery"]);
    assert_eq!(plan_layout_drop(&s, "ch:welcome", "cat:EVENTS", true, &tops()).unwrap().order["EVENTS"], ["ch:build", "div:dots", "ch:offtopic", "ch:welcome"]);
}

#[test]
fn moves_a_sub_category_between_parents_and_beside_when_over_its_insides() {
    let s = layout_order(&concept());
    let to_events = plan_layout_drop(&s, "sub:PRINT", "ch:build", true, &tops()).unwrap();
    assert_eq!(to_events.order["EVENTS"], ["ch:build", "sub:PRINT", "div:dots", "ch:offtopic"]);
    assert_eq!(to_events.order["CRAFT"], ["ch:crafting", "sub:WOOD", "div:line"]);
    let beside = plan_layout_drop(&s, "sub:PRINT", "ch:joinery", false, &tops()).unwrap();
    assert_eq!(beside.order["CRAFT"], ["ch:crafting", "sub:PRINT", "sub:WOOD", "div:line"]);
}

#[test]
fn refuses_a_sub_category_at_the_top_of_the_list() {
    let s = layout_order(&concept());
    assert!(plan_layout_drop(&s, "sub:PRINT", "ch:welcome", true, &tops()).is_none());
    assert!(plan_layout_drop(&s, "sub:PRINT", END_TOP, true, &tops()).is_none());
}

#[test]
fn released_over_itself_or_where_it_is_changes_nothing() {
    let s = layout_order(&concept());
    assert!(plan_layout_drop(&s, "ch:general", "ch:general", true, &tops()).is_none());
    assert!(plan_layout_drop(&s, "ch:general", END_TOP, true, &tops()).is_none());
    assert!(plan_layout_drop(&s, "sub:WOOD", "ch:joinery", true, &tops()).is_none());
}

#[test]
fn builds_the_patch_body_and_the_positions_the_server_writes() {
    let p = plan_layout_drop(&layout_order(&concept()), "div:COMMUNITY", "sub:WOOD", true, &tops()).unwrap();
    let body = layout_patch_body(&p);
    let cs = body["containers"].as_array().unwrap();
    let wood = cs.iter().find(|c| c["parent_category_id"] == "WOOD").unwrap();
    assert_eq!(wood["items"], json!([{ "kind": "channel", "id": "joinery" }, { "kind": "channel", "id": "finishes" }, { "kind": "divider", "id": "COMMUNITY" }]));
    let top = cs.iter().find(|c| c["parent_category_id"].is_null()).unwrap();
    assert_eq!(top["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect::<Vec<_>>(), ["welcome", "general"]);
    assert_eq!(plan_positions(&p)["div:COMMUNITY"], (Some("WOOD".to_string()), 3000));
}

#[test]
fn placeholder_rows_are_never_part_of_a_write() {
    let t = build_tree(&[e("a", None, 1000), e("pending:1", None, 2000)], &[], &[]);
    assert_eq!(layout_order(&t)[TOP], ["ch:a"]);
}

// ── move targets (TalkBack alternative to dragging) ──

#[test]
fn move_targets_offer_up_down_and_every_container() {
    let t = concept();
    let names = |id: &str| id.to_lowercase();
    let m = move_targets(&t, "ch:joinery", &names);
    let labels: Vec<&str> = m.iter().map(|x| x.label.as_str()).collect();
    assert_eq!(labels, ["Move down", "Move to the top of the list", "Move into craft", "Move into print", "Move into events"]);
    // A sub-category: never to the top of the list, never into a sub-category.
    let m = move_targets(&t, "sub:PRINT", &names);
    let labels: Vec<&str> = m.iter().map(|x| x.label.as_str()).collect();
    assert_eq!(labels, ["Move up", "Move down", "Move into events"]);
    // Every target is a real drop.
    for x in move_targets(&t, "div:COMMUNITY", &names) {
        assert!(plan_layout_drop(&layout_order(&t), "div:COMMUNITY", &x.over, x.after, &tops()).is_some(), "{x:?}");
    }
}

// ── off-screen unread with sub-categories ──

#[test]
fn collapsed_sub_category_stands_in_and_a_collapsed_parent_rolls_up_subs() {
    let t = build_tree(&[e("j", Some("WOOD"), 1000), e("p", Some("PRINT"), 1000)], &[e("CRAFT", None, 1000), e("WOOD", Some("CRAFT"), 1000), e("PRINT", Some("CRAFT"), 2000)], &[]);
    let badge = |id: &str| match id { "j" => Some((1u8, 3u32, 0u32)), "p" => Some((2, 1, 1)), _ => None };
    let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
    let m = unread_model(&t, &set(&["PRINT"]), &badge);
    assert_eq!(m.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(), ["ch:j", "cat:PRINT"]);
    assert_eq!((m[1].kind, m[1].mentions, m[1].channel_id.as_str(), m[1].expand.as_deref()), (2, 1, "p", Some("PRINT")));
    let m = unread_model(&t, &set(&["CRAFT"]), &badge);
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].key.as_str(), m[0].kind, m[0].mentions, m[0].channel_id.as_str()), ("cat:CRAFT", 2, 1, "j"));
    assert_eq!(header_rollup(&t, "WOOD", &badge), Some((1, 3)));
    assert_eq!(header_rollup(&t, "CRAFT", &badge), Some((2, 1)));
}

// ── categoryDelete ──

fn role(id: &str, perms: u64, everyone: bool) -> AdminRole {
    AdminRole { role_id: id.into(), name: id.into(), color: -1, position: if everyone { 0 } else { 1 }, permissions: perms, mentionable: false, hoisted: false, is_everyone: everyone, icon: Default::default(), secondary_color: None }
}
fn ov(kind: &str, id: &str, allow: u64, deny: u64) -> Override { Override { target_kind: kind.into(), target_id: id.into(), allow, deny } }

#[test]
fn what_counts_as_private() {
    let v = bits::VIEW_CHANNEL;
    let roles = vec![role("ev", v, true), role("mod", v, false), role("admin", bits::ADMINISTRATOR, false), role("noview", 0, false)];
    assert!(category_restricts_view(&roles, &[ov("role", "ev", 0, v)]), "@everyone denied");
    assert!(category_restricts_view(&roles, &[ov("role", "mod", 0, v)]), "a role's holders lose it");
    assert!(category_restricts_view(&roles, &[ov("member", "u1", 0, v)]), "a member override denying VIEW");
    assert!(!category_restricts_view(&roles, &[ov("role", "mod", v, 0)]), "allow-only overrides do not count");
    assert!(!category_restricts_view(&roles, &[ov("role", "admin", 0, v)]), "ADMINISTRATOR bases are skipped");
    let dark = vec![role("ev", 0, true), role("noview", 0, false)];
    assert!(!category_restricts_view(&dark, &[ov("role", "noview", 0, v)]), "bases without VIEW are skipped");
    assert!(category_restricts_view(&roles, &[ov("role", "noview", 0, v)]), "a role base includes @everyone's VIEW");
    assert!(!category_restricts_view(&roles, &[]));
}

#[test]
fn delete_confirm_wording() {
    let sub = category_delete_confirm("Woodworking", true, Some("Crafting"), false, None);
    assert_eq!(sub.title, "Delete \"Woodworking\"?");
    assert_eq!(sub.message, "Its channels and dividers move up into ‘Crafting’.");
    assert!(!sub.blocked);
    let blocked = category_delete_confirm("Staff", false, None, true, Some(true));
    assert!(blocked.blocked);
    assert_eq!(blocked.title, "Can't delete \"Staff\" yet");
    assert!(blocked.message.starts_with("Move or delete the sub-categories in \"Staff\" first. It's private"));
    assert!(blocked.hint.unwrap().contains("Move to top level"));
    assert!(!category_delete_confirm("Staff", false, None, true, None).blocked, "unknown: let the server decide");
    assert_eq!(category_delete_confirm("Pub", false, None, true, Some(false)).message, "Channels inside will become uncategorized; its sub-categories become categories.");
    assert_eq!(category_delete_confirm("Pub", false, None, false, None).message, "Channels inside will become uncategorized.");
}

// ── shared rules (DTO spec cases) ──

#[test]
fn divider_rules() {
    for s in DIVIDER_STYLES { assert!(is_divider_style(s)); }
    assert!(!is_divider_style("wave") && !is_divider_style("LABEL"));
    assert_eq!(normalize_divider_color("#25E0C8").as_deref(), Some("#25e0c8"));
    for bad in ["25e0c8", "#25e0c", "#25e0c80", "red", "#gggggg", "rgb(1,2,3)", "#25e0c8;x"] { assert!(normalize_divider_color(bad).is_none(), "{bad}"); }
    for ok in ["✂️", "🪵", "👨\u{200D}👩\u{200D}👧", "🇺🇸", "1\u{FE0F}\u{20E3}", "👍🏽"] { assert!(is_valid_layout_emoji(ok), "{ok}"); }
    for bad in ["", "a", "🪵a", "#", "1", "\u{200D}"] { assert!(!is_valid_layout_emoji(bad), "{bad:?}"); }
}

#[test]
fn divider_label_is_the_display_name_rule_at_32_graphemes_and_32_code_points() {
    assert!(is_valid_divider_label("Community"));
    assert!(is_valid_divider_label("Q&A ✨ 3D-printing"));
    assert!(is_valid_divider_label("  padded  "), "trimmed first");
    assert!(is_valid_divider_label(&"a".repeat(32)));
    assert!(!is_valid_divider_label(&"a".repeat(33)));
    assert!(!is_valid_divider_label(""));
    assert!(!is_valid_divider_label("a\u{202E}b"));
    // 16 two-code-point emoji = 16 graphemes but 32 code points: fine; 17 = 34 code points: refused.
    assert!(is_valid_divider_label(&"👍🏽".repeat(16)));
    assert_eq!(divider_label_error(&"👍🏽".repeat(17)).as_deref(), Some("label must be at most 32 characters"));
    assert_eq!(divider_a11y_label("label", Some("Community")), "Section: Community");
    assert_eq!(divider_a11y_label("line", None), "Divider");
}

#[test]
fn divider_rows_parse_defensively() {
    let d = Divider::from_json(&json!({ "divider_id": "d1", "parent_category_id": null, "position": 2000, "style": "label", "label": "Hi", "emoji": "✨", "color": "#25E0C8" })).unwrap();
    assert_eq!((d.parent_category_id.clone(), d.color.as_deref(), d.draw_color()), (None, Some("#25e0c8"), "#25e0c8".to_string()));
    let line = Divider::from_json(&json!({ "divider_id": "d2", "style": "line", "label": "ignored", "color": "#ffffff" })).unwrap();
    assert!(line.label.is_none() && line.color.is_none());
    let bad = Divider::from_json(&json!({ "divider_id": "d3", "style": "label", "color": "url(x)" })).unwrap();
    assert_eq!(bad.draw_color(), DIVIDER_DEFAULT_COLOR);
    assert!(Divider::from_json(&json!({ "style": "line" })).is_none());
}

// ── the phone's list view ──

fn ch(id: &str, kind: &str, cat: Option<&str>, pos: i64) -> Channel {
    Channel { channel_id: id.into(), kind: kind.into(), category_id: cat.map(Into::into), position: pos, ..Default::default() }
}
fn cat(id: &str, kind: &str, pos: i64, parent: Option<&str>) -> Category {
    Category { category_id: id.into(), name: id.into(), kind: kind.into(), position: pos, parent_category_id: parent.map(Into::into), ..Default::default() }
}
fn dv(id: &str, parent: Option<&str>, pos: i64, style: &str) -> Divider {
    Divider { divider_id: id.into(), parent_category_id: parent.map(Into::into), position: pos, style: style.into(), ..Default::default() }
}

#[test]
fn calls_stay_at_the_bottom_with_sub_categories() {
    let l = ServerLayout {
        categories: vec![cat("CRAFT", "text", 1000, None), cat("WOOD", "text", 1000, Some("CRAFT")), cat("CALLS", "huddle", 2000, None), cat("VOICEONLY", "text", 2000, Some("CRAFT"))],
        channels: vec![
            ch("lobby", "huddle", None, 500), ch("general", "text", None, 1000),
            ch("crafting", "text", Some("CRAFT"), 500), ch("joinery", "text", Some("WOOD"), 1000), ch("shop-voice", "voice", Some("WOOD"), 2000),
            ch("hangout", "huddle", Some("CALLS"), 1000), ch("loud", "voice", Some("VOICEONLY"), 1000),
        ],
        dividers: vec![dv("COMMUNITY", None, 1500, "label"), dv("gone", Some("VOICEONLY"), 500, "line")],
        layout_supported: true, category_look_supported: false,
    };
    let v = list_view(&l, false);
    assert_eq!(ids(&v.tree.top), ["general", "COMMUNITY"], "the trailing labelled divider is in the tree…");
    assert!(!v.shown_dividers.contains("COMMUNITY"), "…but not shown (nothing visible under it)");
    assert_eq!(v.tree.categories.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["CRAFT"]);
    // VOICEONLY only held a voice channel: gone (with its divider); WOOD keeps its text channel.
    assert_eq!(ids(&v.tree.categories[0].items), ["crafting", "WOOD"]);
    assert_eq!(ids(&v.tree.categories[0].items[1].items), ["joinery"]);
    assert_eq!(v.calls, ["lobby", "shop-voice", "loud", "hangout"]);
}

#[test]
fn old_api_layout_is_the_flat_list() {
    // No parent ids, no dividers: every category is top-level, channels in position order.
    let l = ServerLayout {
        categories: vec![cat("top", "text", 1000, None), cat("calls", "huddle", 2000, None), cat("empty", "text", 3000, None), cat("emptycalls", "huddle", 4000, None)],
        channels: vec![
            ch("voice-loose", "voice", None, 100), ch("general", "text", None, 200), ch("lounge", "huddle", Some("top"), 300), ch("chat", "text", Some("top"), 400),
            ch("gaming", "huddle", Some("calls"), 500), ch("orphan", "text", Some("gone"), 600), ch("orphan-call", "huddle", Some("gone"), 700),
        ],
        dividers: vec![],
        layout_supported: false, category_look_supported: false,
    };
    let v = list_view(&l, false);
    assert_eq!(ids(&v.tree.top), ["general", "orphan"]);
    let cats: Vec<(&str, Vec<&str>)> = v.tree.categories.iter().map(|c| (c.id.as_str(), ids(&c.items))).collect();
    assert_eq!(cats, vec![("top", vec!["chat"]), ("empty", vec![])]);
    assert_eq!(v.calls, ["voice-loose", "orphan-call", "lounge", "gaming"]);
}

#[test]
fn category_path_breadcrumb() {
    let mut wood = cat("WOOD", "text", 1, Some("CRAFT"));
    wood.name = "Woodworking".into();
    wood.icon_emoji = Some("🪵".into());
    let mut craft = cat("CRAFT", "text", 1, None);
    craft.name = "Crafting".into();
    let cats = vec![craft, wood];
    assert_eq!(category_path(&cats, "WOOD").as_deref(), Some("Crafting › 🪵 Woodworking"));
    assert_eq!(category_path(&cats, "CRAFT").as_deref(), Some("Crafting"));
    assert_eq!(category_path(&cats, "nope"), None);
}

#[test]
fn apply_plan_moves_rows_in_the_cached_layout() {
    let mut l = ServerLayout {
        categories: vec![cat("CRAFT", "text", 1000, None), cat("WOOD", "text", 2000, Some("CRAFT"))],
        channels: vec![ch("a", "text", None, 1000), ch("j", "text", Some("WOOD"), 1000)],
        dividers: vec![dv("d", None, 2000, "line")],
        layout_supported: true, category_look_supported: false,
    };
    let v = list_view(&l, true);
    let t: HashSet<String> = ["CRAFT".to_string()].into();
    let p = plan_layout_drop(&layout_order(&v.tree), "ch:a", "ch:j", true, &t).unwrap();
    apply_plan(&mut l, &p);
    let a = l.channels.iter().find(|c| c.channel_id == "a").unwrap();
    assert_eq!((a.category_id.as_deref(), a.position), (Some("WOOD"), 2000));
    // Legacy reorder list (old API): top first, then category by category.
    let flat = build_tree(&[e("x", None, 1), e("y", Some("C"), 1)], &[e("C", None, 1)], &[]);
    let o = layout_order(&flat);
    let p = plan_layout_drop(&o, "ch:x", "cat:C", true, &["C".to_string()].into()).unwrap();
    assert_eq!(legacy_channel_order(&p.order, &flat), vec![("y".to_string(), Some("C".to_string())), ("x".to_string(), Some("C".to_string()))]);
}

// ── dividers-roles lane: the 2026-11-16 styles, Calls dividers, divider categories ──

#[test]
fn the_seven_styles_keep_their_label_and_colour() {
    // desktop ChannelDividerRow: label / header / pill / text carry text + colour; line / dots / space never do.
    for st in ["label", "header", "pill", "text"] {
        let d = Divider::from_json(&json!({ "divider_id": "d", "style": st, "label": "Ranked", "color": "#FF6B5E", "emoji": "🎮" })).unwrap();
        assert_eq!(d.style, st);
        assert_eq!(d.label.as_deref(), Some("Ranked"), "{st}");
        assert_eq!(d.draw_color(), "#ff6b5e");
        assert_eq!(divider_a11y_label(&d.style, d.label.as_deref()), "Section: Ranked");
    }
    for st in ["line", "dots", "space"] {
        let d = Divider::from_json(&json!({ "divider_id": "d", "style": st, "label": "x", "color": "#ff6b5e" })).unwrap();
        assert!(d.label.is_none() && d.color.is_none(), "{st}");
    }
    // An unknown (newer) style draws as a line, never vanishes.
    assert_eq!(Divider::from_json(&json!({ "divider_id": "d", "style": "zigzag", "label": "x" })).unwrap().style, "line");
    assert_eq!(DIVIDER_STYLES.len(), 7);
    assert!(is_label_divider_style("pill") && !is_label_divider_style("dots"));
}

#[test]
fn list_kind_defaults_to_text_and_reads_calls() {
    assert_eq!(Divider::from_json(&json!({ "divider_id": "d", "style": "line" })).unwrap().list_kind, "text");
    assert_eq!(Divider::from_json(&json!({ "divider_id": "d", "style": "line", "list_kind": "calls" })).unwrap().list_kind, "calls");
    assert_eq!(Divider::from_json(&json!({ "divider_id": "d", "style": "line", "list_kind": "bogus" })).unwrap().list_kind, "text");
}

#[test]
fn a_header_style_divider_hides_like_a_labelled_one() {
    // `header` heads the section UNDER it: with nothing below it is hidden from members (desktop dividerVisibility).
    let l = ServerLayout {
        categories: vec![],
        channels: vec![ch("a", "text", None, 1000)],
        dividers: vec![{ let mut d = dv("H", None, 2000, "header"); d.label = Some("x".into()); d }, dv("L", None, 500, "line")],
        layout_supported: true, category_look_supported: false,
    };
    let v = list_view(&l, false);
    assert!(!v.shown_dividers.contains("H"));
    assert!(v.shown_dividers.contains("L"), "a plain divider shows with content beside it");
    let m = list_view(&l, true);
    assert!(m.faded_dividers.contains("H"), "managers see it, marked");
}

fn calls_layout() -> ServerLayout {
    let mut cd = dv("CD-TOP", None, 1500, "header"); cd.list_kind = "calls".into();
    let mut rk = dv("CD-RANK", Some("GAMES"), 1500, "pill"); rk.list_kind = "calls".into();
    let mut stray = dv("CD-EMPTY", Some("STUDY"), 9000, "pill"); stray.list_kind = "calls".into();
    let mut study = cat("STUDY", "huddle", 3000, None); study.header_style = Some("header".into()); study.header_color = Some("#a78bfa".into());
    ServerLayout {
        categories: vec![cat("TEXT", "text", 1000, None), cat("GAMES", "huddle", 2000, None), study],
        channels: vec![
            ch("general", "text", None, 1000), ch("chat", "text", Some("TEXT"), 1000), ch("loud", "voice", Some("TEXT"), 2000),
            ch("hangout", "huddle", None, 1000), ch("quick", "huddle", None, 2000),
            ch("squad", "huddle", Some("GAMES"), 1000), ch("ranked", "huddle", Some("GAMES"), 2000), ch("focus", "huddle", Some("STUDY"), 1000),
        ],
        dividers: vec![dv("TEXT-LINE", Some("TEXT"), 1500, "line"), cd, rk, stray],
        layout_supported: true, category_look_supported: true,
    }
}

#[test]
fn the_calls_block_has_its_categories_and_dividers() {
    let v = list_view(&calls_layout(), false);
    let rows: Vec<String> = v.calls_rows.iter().map(|r| match &r.row {
        CallsRow::Header(id) => format!("[{id}]"), CallsRow::Channel(id) => id.clone(), CallsRow::Divider(id) => format!("~{id}"),
    }).collect();
    // top of Calls (channels + the Calls divider in position order), the voice channel filed in a TEXT category,
    // then each Calls category with its items. The trailing labelled divider in STUDY is hidden (nothing under it).
    assert_eq!(rows, ["hangout", "~CD-TOP", "quick", "loud", "[GAMES]", "squad", "~CD-RANK", "ranked", "[STUDY]", "focus"]);
    assert_eq!(v.calls, ["hangout", "quick", "loud", "squad", "ranked", "focus"]);
    assert_eq!(v.calls_rows.iter().find(|r| r.row == CallsRow::Channel("ranked".into())).unwrap().section.as_deref(), Some("GAMES"));
    // Calls dividers never leak into the text tree; the text divider stays there.
    let text_divs: Vec<&str> = v.tree.categories.iter().flat_map(|c| c.items.iter().filter(|n| n.kind == Kind::Divider).map(|n| n.id.as_str())).collect();
    assert_eq!(text_divs, ["TEXT-LINE"]);
    let m = list_view(&calls_layout(), true);
    assert!(m.faded_dividers.contains("CD-EMPTY"));
}

#[test]
fn a_calls_divider_filed_in_a_calls_category_counts_even_without_list_kind() {
    // An API row inside a huddle category is a Calls divider whatever list_kind says (desktop: kind of the category).
    let mut l = calls_layout();
    l.dividers.iter_mut().for_each(|d| if d.divider_id == "CD-RANK" { d.list_kind = "text".into() });
    let v = list_view(&l, false);
    assert!(v.calls_rows.iter().any(|r| r.row == CallsRow::Divider("CD-RANK".into())));
}

#[test]
fn divider_category_look() {
    assert_eq!(category_divider_look(Some("pill"), Some("#4ADE80")), Some(("pill".into(), "#4ade80".into())));
    assert_eq!(category_divider_look(Some("header"), None), Some(("header".into(), DIVIDER_DEFAULT_COLOR.into())));
    assert_eq!(category_divider_look(Some("header"), Some("javascript:")), Some(("header".into(), DIVIDER_DEFAULT_COLOR.into())));
    assert_eq!(category_divider_look(Some("line"), Some("#4ade80")), None, "only label styles are a divider look");
    assert_eq!(category_divider_look(None, Some("#4ade80")), None);
}

#[test]
fn calls_drop_plans_match_desktop_plan_calls_drop() {
    let l = calls_layout();
    // Move "ranked" above "squad" inside GAMES: one container.
    let p = plan_calls_drop(&l, "ch:ranked", Some("ch:squad"), Some("GAMES")).unwrap();
    assert_eq!(p, vec![(Some("GAMES".to_string()), vec!["ch:ranked".to_string(), "ch:squad".into(), "div:CD-RANK".into()])]);
    // Move "div:CD-RANK" down past "ranked".
    let p = plan_calls_drop(&l, "div:CD-RANK", Some("ch:ranked"), Some("GAMES")).unwrap();
    assert_eq!(p[0].1, ["ch:squad", "ch:ranked", "div:CD-RANK"]);
    // Into another Calls category (end), source container listed too.
    let p = plan_calls_drop(&l, "ch:hangout", None, Some("STUDY")).unwrap();
    assert_eq!(p[0], (Some("STUDY".to_string()), vec!["ch:focus".to_string(), "div:CD-EMPTY".into(), "ch:hangout".into()]));
    assert_eq!(p[1], (None, vec!["div:CD-TOP".to_string(), "ch:quick".into()]));
    let body = calls_patch_body(&p);
    assert_eq!(body["containers"][0]["list_kind"], "calls");
    assert_eq!(body["containers"][1]["parent_category_id"], serde_json::Value::Null);
    assert_eq!(body["containers"][0]["items"][2], json!({ "kind": "channel", "id": "hangout" }));
    // Not a Calls item / not a Calls category: no plan.
    assert!(plan_calls_drop(&l, "ch:general", None, None).is_none());
    assert!(plan_calls_drop(&l, "ch:squad", None, Some("TEXT")).is_none());
}
