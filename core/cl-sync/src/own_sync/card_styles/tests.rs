//! Pinned to desktop's `utils/cardStyleSync.ts`: `test-vectors/card-style-sync.json` (tools/card-style-vectors/sync-gen.sh).
use super::*;

fn vectors() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-vectors/card-style-sync.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("card-style-sync vectors")).unwrap()
}

fn state_of(v: &Value) -> StyleState {
    let items = v["items"].as_array().unwrap().iter().map(|i| SyncItem {
        id: i["id"].as_str().unwrap().into(), name: i["name"].as_str().unwrap().into(), style: i["style"].clone(),
        created: i["created"].as_f64().unwrap(), at: i["at"].as_f64().unwrap(),
    }).collect();
    let tombstones = v["tombstones"].as_object().unwrap().iter().map(|(k, t)| (k.clone(), t.as_f64().unwrap())).collect();
    StyleState { items, tombstones }
}

fn to_json(s: &StyleState) -> Value {
    serde_json::from_str::<Value>(&build_payload(s, 0.0)).map(|mut v| { let o = v.as_object_mut().unwrap(); o.remove("v"); o.remove("writtenAt"); v }).unwrap()
}

/// Same items in the same order; tombstones as a set (JavaScript object key order is an artefact).
fn same_json(a: &StyleState, want: &Value) -> bool {
    let w = state_of(want);
    same_state(a, &w) && a.items.iter().zip(&w.items).all(|(x, y)| x.name == y.name && js_json::stringify(&x.style) == js_json::stringify(&y.style))
}

#[test]
fn slot_identity() {
    let v = vectors();
    assert_eq!(SLOT, v["slot"]);
    assert_eq!(MAGIC, v["magic"]);
}

#[test]
fn parse_matches_desktop() {
    let v = vectors();
    let now = v["now"].as_f64().unwrap();
    let (mut ok, mut err) = (0, 0);
    for c in v["parse"].as_array().unwrap() {
        let text = c["text"].as_str().unwrap();
        let text = if text == "<oversize>" { "x".repeat(MAX_PAYLOAD_BYTES + 1) } else { text.to_owned() };
        match parse_payload(&text, now) {
            Ok(s) => { ok += 1; assert!(same_json(&s, &c["out"]), "parse {text}\n ours {}\n desk {}", to_json(&s), c["out"]); }
            Err(_) => { err += 1; assert_eq!(c["out"], "error", "parse {text} refused, desktop {}", c["out"]); }
        }
    }
    assert!(ok > 1000 && err > 50, "{ok} ok, {err} refused");
}

#[test]
fn merge_matches_desktop_both_ways() {
    let v = vectors();
    let now = v["now"].as_f64().unwrap();
    for c in v["merge"].as_array().unwrap() {
        let (a, b) = (state_of(&c["a"]), state_of(&c["b"]));
        let ab = merge(&a, &b, now);
        let ba = merge(&b, &a, now);
        assert!(same_json(&ab, &c["ab"]), "merge a,b\n a {}\n b {}\n ours {}\n desk {}", c["a"], c["b"], to_json(&ab), c["ab"]);
        assert!(same_json(&ba, &c["ba"]), "merge b,a");
        // Idempotent.
        assert!(same_state(&merge(&ab, &ab, now), &ab));
        assert!(ab.items.len() <= card_style::LIBRARY_MAX);
    }
}

#[test]
fn local_state_restamp_and_payload_match_desktop() {
    let v = vectors();
    let now = v["now"].as_f64().unwrap();
    for c in v["local"].as_array().unwrap() {
        let lib: Vec<LibraryItem> = c["lib"].as_array().unwrap().iter().map(|i| LibraryItem { id: i["id"].as_str().unwrap().into(), name: i["name"].as_str().unwrap().into(), style: i["style"].clone() }).collect();
        let meta = parse_meta(Some(c["raw"].as_str().unwrap()), now);
        let want_meta: Value = serde_json::from_str(c["meta"].as_str().unwrap()).unwrap();
        let ours_meta: Value = serde_json::from_str(&serialize_meta(&meta)).unwrap();
        assert_eq!(ours_meta["stamps"], want_meta["stamps"], "meta {}", c["raw"]);
        assert_eq!(ours_meta["tombstones"].as_object().map(|o| o.len()), want_meta["tombstones"].as_object().map(|o| o.len()));
        let state = build_local_state(&lib, &meta);
        assert!(same_json(&state, &c["state"]), "local {}\n ours {}\n desk {}", c["raw"], to_json(&state), c["state"]);
        assert!(same_json(&restamp_all(&state, now), &c["restamped"]), "restamp");
        // The payload byte for byte, up to the tombstones' key order (a JavaScript object's integer-like keys go first).
        let ours: Value = serde_json::from_str(&build_payload(&state, now)).unwrap();
        let desk: Value = serde_json::from_str(c["payload"].as_str().unwrap()).unwrap();
        assert_eq!(ours, desk);
        if state.tombstones.iter().all(|(k, _)| k.parse::<u64>().is_err()) {
            assert_eq!(build_payload(&state, now), c["payload"].as_str().unwrap());
        }
    }
}

fn db() -> cl_store::rusqlite::Connection {
    let c = cl_store::rusqlite::Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
    c
}

#[test]
fn backup_and_transfer_kv_round_trip_like_desktop() {
    // What desktop's vault carries: the raw library string, its meta record, the mode.
    let lib = json!({ "v": 1, "items": [
        { "id": "s1", "name": "Warm card", "style": { "v": 1, "text": "#ffefd2" } },
        { "id": "s2", "name": "Bad", "style": { "v": 2 } },
        { "id": "s3", "name": "Rules", "style": serde_json::from_str::<Value>(card_style::TEMPLATES[0].style).unwrap() },
    ] }).to_string();
    let meta = json!({ "v": 1, "stamps": { "s1": { "created": 5, "at": 7 } }, "tombstones": { "gone": 9 } }).to_string();
    let mut kv = Map::new();
    kv.insert(card_style::LIBRARY_KV_KEY.into(), Value::String(lib));
    kv.insert(card_style::LIBRARY_META_KV_KEY.into(), Value::String(meta));
    kv.insert(card_style::MODE_KV_KEY.into(), Value::String("static".into()));
    kv.insert("cipherline_server_rail_layout_{uid}".into(), Value::String("{}".into()));
    let c = db();
    assert!(import_kv(&c, &kv, 1_800_000_000_000));
    let got = load_library(&c);
    assert_eq!(got.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["s1", "s3"], "invalid item dropped on import");
    assert_eq!(repo::meta_get(&c, "setting:message_styles_mode").unwrap().as_deref(), Some("static"));
    // Export: the same three keys, desktop's shapes.
    let out = export_kv(&c);
    assert_eq!(out.len(), 3);
    let back = card_style::read_library(out[card_style::LIBRARY_KV_KEY].as_str().unwrap());
    assert_eq!(back, got);
    let m = parse_meta(out[card_style::LIBRARY_META_KV_KEY].as_str(), 1_800_000_000_000.0);
    assert_eq!(m.stamps.get("s1"), Some(&(5.0, 7.0)));
    assert_eq!(m.tombstones, vec![("gone".to_string(), 9.0)]);
    assert!(is_kv_key(card_style::LIBRARY_KV_KEY) && is_kv_key(card_style::MODE_KV_KEY) && !is_kv_key("cipherline_card_styles_x"));
    // A device that never had a library exports nothing for it.
    assert!(export_kv(&db()).is_empty());
    // Nothing carried: nothing changes.
    assert!(!import_kv(&c, &Map::new(), 0));
    assert_eq!(load_library(&c).len(), 2);
}

#[test]
fn restore_restamps_so_the_restored_library_wins() {
    let c = db();
    let lib = vec![LibraryItem { id: "a".into(), name: "A".into(), style: json!({ "v": 1, "text": "#fff" }) }];
    repo::meta_set(&c, card_style::LIBRARY_META, &card_style::write_library(&lib)).unwrap();
    repo::meta_set(&c, card_style::LIBRARY_STAMPS_META, &json!({ "v": 1, "stamps": {}, "tombstones": { "a": 3 } }).to_string()).unwrap();
    let now = 1_800_000_000_000.0;
    let st = load_state(&c, now);
    assert_eq!(st.items.len(), 0, "an older tombstone than the unstamped item (at = 1)? no: 3 > 1, the tombstone wins locally");
    // A restored library with no stamps but a newer restore: restamp makes it win over a remote tombstone.
    let restored = restamp_all(&build_local_state(&lib, &StyleMeta::default()), now);
    let remote = StyleState { items: vec![], tombstones: vec![("a".into(), now - 5.0)] };
    assert_eq!(merge(&restored, &remote, now).items.len(), 1);
}

// ── desktop's own cardStyleSync.test.ts cases, ported one for one ─────────────────────────────

const NOW: f64 = 1_800_000_000_000.0;
const B: f64 = NOW - 1_000_000.0;
fn st() -> Value { json!({ "v": 1, "text": "#ffffff" }) }
fn item(id: &str, at: f64) -> SyncItem { SyncItem { id: id.into(), name: format!("n-{id}"), style: st(), created: at, at } }
fn with(mut i: SyncItem, f: impl FnOnce(&mut SyncItem)) -> SyncItem { f(&mut i); i }
fn s(items: Vec<SyncItem>, tombs: &[(&str, f64)]) -> StyleState { StyleState { items, tombstones: tombs.iter().map(|(k, v)| ((*k).into(), *v)).collect() } }
fn ids(x: &StyleState) -> Vec<&str> { x.items.iter().map(|i| i.id.as_str()).collect() }

#[test]
fn desktop_merge_commutative_idempotent() {
    let a = s(vec![item("x", B + 10.0), item("y", B + 20.0)], &[("z", B + 30.0)]);
    let b = s(vec![with(item("y", B + 25.0), |i| i.name = "renamed".into()), item("z", B + 5.0)], &[("x", B + 15.0)]);
    let (ab, ba) = (merge(&a, &b, NOW), merge(&b, &a, NOW));
    assert!(same_state(&ab, &ba));
    assert!(same_state(&merge(&ab, &b, NOW), &ab) && same_state(&merge(&ab, &a, NOW), &ab));
    assert_eq!(ids(&ab), ["y"]);
    assert_eq!(ab.items[0].name, "renamed");
}

#[test]
fn desktop_edit_vs_delete_and_no_resurrection() {
    let edited = s(vec![with(item("a", B + 10.0), |i| { i.name = "edited".into(); i.at = B + 20.0 })], &[]);
    let del30 = s(vec![], &[("a", B + 30.0)]);
    assert!(ids(&merge(&edited, &del30, NOW)).is_empty() && ids(&merge(&del30, &edited, NOW)).is_empty());
    let del15 = s(vec![], &[("a", B + 15.0)]);
    assert_eq!(ids(&merge(&edited, &del15, NOW)), ["a"]);
    assert_eq!(ids(&merge(&del15, &edited, NOW)), ["a"]);
    let stale = s(vec![item("a", B + 10.0)], &[]);
    let m = merge(&stale, &s(vec![], &[("a", B + 50.0)]), NOW);
    assert!(m.items.is_empty() && m.tombstones == vec![("a".to_string(), B + 50.0)]);
    assert!(same_state(&merge(&m, &stale, NOW), &m));
}

#[test]
fn desktop_ties_order_cap_prune_unheard() {
    assert_eq!(ids(&merge(&s(vec![item("a", 10.0)], &[]), &s(vec![], &[("a", 10.0)]), NOW)), ["a"]);
    assert_eq!(ids(&merge(&s(vec![], &[("a", 10.0)]), &s(vec![item("a", 10.0)], &[]), NOW)), ["a"]);
    let (p, q) = (with(item("a", 10.0), |i| i.name = "alpha".into()), with(item("a", 10.0), |i| i.name = "beta".into()));
    assert_eq!(merge(&s(vec![p.clone()], &[]), &s(vec![q.clone()], &[]), NOW).items[0].name, "alpha");
    assert_eq!(merge(&s(vec![q], &[]), &s(vec![p], &[]), NOW).items[0].name, "alpha");
    let m = merge(&s(vec![with(item("b", 5.0), |i| i.created = 2.0)], &[]), &s(vec![with(item("a", 7.0), |i| i.created = 2.0), with(item("c", 1.0), |i| i.created = 1.0)], &[]), NOW);
    assert_eq!(ids(&m), ["c", "a", "b"]);
    let mk = |pre: &str| (0..20).map(|i| with(item(&format!("{pre}{i}"), 10.0), |x| x.created = 100.0 + i as f64)).collect::<Vec<_>>();
    let (a, b) = (s(mk("a"), &[]), s(mk("b"), &[]));
    let (ab, ba) = (merge(&a, &b, NOW), merge(&b, &a, NOW));
    assert_eq!(ab.items.len(), 24);
    assert!(same_state(&ab, &ba) && ab.tombstones.is_empty());
    assert_eq!(ab.items.iter().map(|i| i.created).fold(f64::INFINITY, f64::min), 108.0);
    let m = merge(&s(vec![], &[]), &s(vec![], &[("old", NOW - TOMBSTONE_TTL_MS - 1.0), ("fresh", NOW - 1000.0)]), NOW);
    assert_eq!(m.tombstones, vec![("fresh".to_string(), NOW - 1000.0)]);
    assert_eq!(ids(&merge(&s(vec![item("a", 5.0)], &[]), &s(vec![], &[]), NOW)), ["a"]);
}

#[test]
fn desktop_legacy_library_restamp_meta() {
    let lib = vec![LibraryItem { id: "b".into(), name: "B".into(), style: st() }, LibraryItem { id: "a".into(), name: "A".into(), style: st() }];
    let l = build_local_state(&lib, &StyleMeta::default());
    assert_eq!(l.items.iter().map(|i| (i.id.as_str(), i.at)).collect::<Vec<_>>(), [("b", 1.0), ("a", 1.0)]);
    assert_eq!(ids(&merge(&l, &s(vec![], &[("a", 2.0)]), NOW)), ["b"]);
    let mut meta = StyleMeta::default();
    meta.stamps.insert("a".into(), (5.0, 9.0));
    meta.tombstones.push(("a".into(), 3.0));
    let w = build_local_state(&lib, &meta);
    assert_eq!(ids(&w), ["b", "a"]);
    assert!(w.tombstones.is_empty());
    let r = restamp_all(&s(vec![item("a", 10.0)], &[("a", 5.0), ("z", 7.0)]), NOW);
    assert_eq!(r.items[0].at, NOW);
    assert_eq!(r.tombstones, vec![("z".to_string(), 7.0)]);
    let m = meta_from_state(&s(vec![with(item("a", 10.0), |i| i.created = 4.0)], &[("z", 9.0)]));
    assert_eq!(parse_meta(Some(&serialize_meta(&m)), NOW), m);
    for bad in [None, Some(""), Some("{"), Some("[]"), Some(r#"{"v":2}"#), Some(r#"{"v":1,"stamps":{"a":{"created":"x","at":1}}}"#)] {
        assert_eq!(parse_meta(bad, NOW), StyleMeta::default());
    }
}

#[test]
fn desktop_payload_untrusted() {
    let x = s(vec![with(item("a", 10.0), |i| { i.name = "Warm".into(); i.created = 3.0 })], &[("gone", 4.0)]);
    assert!(same_state(&parse_payload(&build_payload(&x, NOW), NOW).unwrap(), &x));
    let good = |over: Value| { let mut v = json!({ "v": 1, "writtenAt": NOW, "items": [{ "id": "a", "name": " Warm ", "style": { "v": 1, "text": "#FFF" }, "created": 5, "at": 6 }], "tombstones": { "gone": 7 } }); for (k, val) in over.as_object().unwrap() { if val.is_null() { v.as_object_mut().unwrap().remove(k); } else { v[k] = val.clone(); } } v.to_string() };
    let p = parse_payload(&good(json!({})), NOW).unwrap();
    assert_eq!((p.items[0].name.as_str(), &p.items[0].style), ("Warm", &json!({ "v": 1, "text": "#ffffff" })));
    assert!(parse_payload(&good(json!({ "v": 2 })), NOW).is_err());
    assert!(parse_payload(&good(json!({ "v": null })), NOW).is_err());
    assert!(parse_payload("not json", NOW).is_err() && parse_payload("[]", NOW).is_err());
    assert!(parse_payload(&good(json!({ "items": "x" })), NOW).is_err());
    assert!(parse_payload(&"x".repeat(MAX_PAYLOAD_BYTES + 1), NOW).is_err());
    let items = json!([
        { "id": "../etc/passwd", "name": "x", "style": st(), "created": 1, "at": 1 },
        { "id": "bad-style", "name": "x", "style": "nope", "created": 1, "at": 1 },
        { "id": "evil", "name": "x", "style": { "v": 1, "text": "url(javascript:alert(1))" }, "created": 1, "at": 1 },
        { "id": "noname", "name": "   ", "style": st(), "created": 1, "at": 1 },
        { "id": "future", "name": "x", "style": st(), "created": 1, "at": NOW + 48.0 * 3_600_000.0 },
        { "id": "neg", "name": "x", "style": st(), "created": -1, "at": 1 },
        { "id": "nan", "name": "x", "style": st(), "created": 1, "at": "x" },
        { "id": "n".repeat(65), "name": "x", "style": st(), "created": 1, "at": 1 },
        null, 7, "x",
        { "id": "ok", "name": "x".repeat(100), "style": st(), "created": 1, "at": 1 },
        { "id": "ok", "name": "dup", "style": st(), "created": 1, "at": 1 },
    ]);
    let p = parse_payload(&json!({ "v": 1, "items": items, "tombstones": {} }).to_string(), NOW).unwrap();
    assert_eq!(ids(&p), ["ok"]);
    assert_eq!(p.items[0].name.len(), 40);
    assert!(p.tombstones.is_empty());
    let many: Vec<Value> = (0..60).map(|i| json!({ "id": format!("i{i}"), "name": "x", "style": st(), "created": i, "at": i + 1 })).collect();
    let mut tombs = Map::new();
    for i in 0..500 { tombs.insert(format!("t{i}"), json!(1)); }
    tombs.insert("i0".into(), json!(1)); tombs.insert("i1".into(), json!(99));
    let p = parse_payload(&json!({ "v": 1, "items": many, "tombstones": tombs }).to_string(), NOW).unwrap();
    assert!(p.items.len() <= 24 && p.tombstones.len() <= 200);
    let q = parse_payload(&json!({ "v": 1, "items": [{ "id": "k", "name": "x", "style": st(), "created": 1, "at": 5 }], "tombstones": { "k": 5 } }).to_string(), NOW).unwrap();
    assert_eq!(ids(&q), ["k"]);
    let r = parse_payload(&json!({ "v": 1, "items": [{ "id": "k", "name": "x", "style": st(), "created": 1, "at": 5 }], "tombstones": { "k": 6 } }).to_string(), NOW).unwrap();
    assert!(ids(&r).is_empty());
    assert_eq!(r.tombstones, vec![("k".to_string(), 6.0)]);
}
