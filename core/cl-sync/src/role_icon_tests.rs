//! Role icons: the display rule case by case from desktop's `roleStyle.test.ts` (`roleIconOf / getTopIconRole`,
//! `buildMemberRoleDecor`) and the API's `role-icons.service.spec.ts` validation cases, the wire decode from the real role
//! entity shape (`apps/api/src/entities/role.entity.ts`, 2026-11-22 staging), and the engine against a FAKE of the routes
//! (`roles.controller.ts` `PUT/DELETE roles/:rid/icon`, `PATCH roles/:rid`, `attachments/initiate` purpose `role_icon`,
//! `attachments/emoji-downloads`) including a server that predates the feature. No real Cipherline host.
use super::*;
use crate::server_admin::AdminRole;
use crate::server_mod::{parse_roles, RoleRow};
use cl_net::NetError;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn role(id: &str, pos: i64, emoji: Option<&str>) -> RoleRow {
    RoleRow { role_id: id.into(), name: id.into(), position: pos, icon: RoleIconFields { emoji: emoji.map(Into::into), ..Default::default() }, ..Default::default() }
}
fn image_role(id: &str, pos: i64, att: Option<&str>, key: Option<&str>, nonce: Option<&str>) -> RoleRow {
    RoleRow { role_id: id.into(), name: id.into(), position: pos, icon: RoleIconFields { attachment_id: att.map(Into::into), key_b64: key.map(Into::into), nonce_b64: nonce.map(Into::into), ..Default::default() }, ..Default::default() }
}
fn ids(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

// ── roleIconOf ──────────────────────────────────────────────────────────────────────

#[test]
fn an_emoji_icon_an_image_icon_that_needs_all_three_fields_and_none() {
    assert_eq!(role_icon_of(&role("a", 1, Some("🔥"))), Some(RoleIcon::Emoji { emoji: "🔥".into(), role_name: "a".into(), role_id: "a".into() }));
    assert_eq!(role_icon_of(&image_role("b", 1, Some("att"), Some("k"), Some("n"))), Some(RoleIcon::Image { attachment_id: "att".into(), role_name: "b".into(), role_id: "b".into() }));
    assert_eq!(role_icon_of(&image_role("c", 1, Some("att"), Some("k"), None)), None, "no nonce");
    assert_eq!(role_icon_of(&image_role("c2", 1, Some("att"), None, Some("n"))), None, "no key");
    assert_eq!(role_icon_of(&image_role("c3", 1, None, Some("k"), Some("n"))), None, "no attachment");
    assert_eq!(role_icon_of(&role("d", 1, Some(""))), None, "an empty emoji");
    assert_eq!(role_icon_of(&role("e", 1, Some(&"x".repeat(33)))), None, "over 32 UTF-16 units");
    assert!(role_icon_of(&role("e2", 1, Some(&"x".repeat(32)))).is_some(), "exactly 32 is fine");
    assert_eq!(role_icon_of(&role("f", 1, None)), None, "an old API sends no fields");
}

#[test]
fn the_32_unit_cap_counts_utf16_like_javascript() {
    // "😀" is 2 UTF-16 units: 16 of them are 32 (kept), 17 are 34 (refused). Counting chars (16/17) or bytes (64/68) would differ.
    assert!(role_icon_of(&role("a", 1, Some(&"😀".repeat(16)))).is_some());
    assert!(role_icon_of(&role("a", 1, Some(&"😀".repeat(17)))).is_none());
}

#[test]
fn everyone_never_carries_an_icon_even_if_the_row_says_so() {
    let mut r = role("ev", 0, Some("🔥"));
    r.is_everyone = true;
    assert_eq!(role_icon_of(&r), None);
}

#[test]
fn an_emoji_wins_when_a_row_somehow_has_both() {
    let mut r = image_role("x", 1, Some("att"), Some("k"), Some("n"));
    r.icon.emoji = Some("💎".into());
    assert!(matches!(role_icon_of(&r), Some(RoleIcon::Emoji { .. })));
}

// ── getTopIconRole ──────────────────────────────────────────────────────────────────

fn ladder() -> Vec<RoleRow> {
    let mut ev = role("ev", 0, Some("🌍"));
    ev.is_everyone = true;
    vec![role("admin", 5000, None), role("mod", 3000, Some("🛡️")), role("vip", 2000, Some("💎")), ev]
}

#[test]
fn the_highest_role_that_has_an_icon_wins_and_icon_less_higher_roles_are_skipped() {
    let roles = ladder();
    assert_eq!(top_icon_role(&ids(&["admin", "mod", "vip", "ev"]), &roles).map(|r| r.role_id.as_str()), Some("mod"));
    assert_eq!(top_icon_role(&ids(&["vip"]), &roles).map(|r| r.role_id.as_str()), Some("vip"));
    assert!(top_icon_role(&ids(&["admin"]), &roles).is_none());
    assert!(top_icon_role(&[], &roles).is_none());
    assert!(top_icon_role(&ids(&["ev"]), &roles).is_none(), "@everyone is never the icon role");
}

#[test]
fn it_is_not_the_colour_role_nor_the_hoisted_role() {
    let mut roles = ladder();
    roles[0].color = Some("#ff0000".into());      // the top COLOUR role, no icon
    roles[0].hoisted = true;                      // the top HOISTED role, no icon
    assert_eq!(member_icon(&ids(&["admin", "vip"]), &roles).map(|i| i.role_id().to_owned()), Some("vip".into()));
}

#[test]
fn a_tie_keeps_the_first_role_in_list_order() {
    // desktop replaces the best only on a strictly greater position
    let roles = vec![role("first", 1000, Some("🔥")), role("second", 1000, Some("🌊"))];
    assert_eq!(top_icon_role(&ids(&["second", "first"]), &roles).map(|r| r.role_id.as_str()), Some("first"));
}

#[test]
fn exactly_one_icon_per_member_never_several() {
    let roles = ladder();
    let icon = member_icon(&ids(&["mod", "vip"]), &roles).unwrap();
    assert_eq!((icon.role_id(), icon.label().as_str()), ("mod", "mod role icon"));
}

#[test]
fn an_old_api_with_no_fields_yields_nothing() {
    let roles = vec![role("r", 1000, None)];
    assert!(member_icon(&ids(&["r"]), &roles).is_none());
}

#[test]
fn the_admin_role_row_follows_the_same_rule() {
    let roles = vec![
        AdminRole { role_id: "a".into(), name: "A".into(), position: 2000, ..Default::default() },
        AdminRole { role_id: "b".into(), name: "B".into(), position: 1000, icon: RoleIconFields { emoji: Some("🔥".into()), ..Default::default() }, ..Default::default() },
    ];
    assert_eq!(member_icon(&ids(&["a", "b"]), &roles).map(|i| i.role_id().to_owned()), Some("b".into()));
}

// ── the wire, from the real entity shape ────────────────────────────────────────────

#[test]
fn the_roles_list_decodes_with_and_without_the_new_fields() {
    let v = json!([
        { "role_id": "r1", "server_id": "s", "name": "Mods", "color": 2500000, "secondary_color": -1, "icon_emoji": "🛡️", "icon_attachment_id": null,
          "icon_key_b64": null, "icon_nonce_b64": null, "position": 3000, "permissions": "8", "mentionable": true, "hoisted": true, "is_everyone": false },
        { "role_id": "r2", "server_id": "s", "name": "Art", "color": -1, "secondary_color": -1, "icon_emoji": null, "icon_attachment_id": "0f0e0d0c-0b0a-4000-8000-000000000001",
          "icon_key_b64": "a2V5", "icon_nonce_b64": "bm9uY2U=", "position": 2000, "permissions": "0", "mentionable": false, "hoisted": false, "is_everyone": false },
        { "role_id": "r3", "name": "Old", "color": -1, "position": 1000, "permissions": "0", "mentionable": false, "hoisted": false, "is_everyone": false },
    ]);
    let rows = parse_roles(&v);
    assert_eq!(rows[0].icon.emoji.as_deref(), Some("🛡️"));
    assert_eq!(rows[1].icon, RoleIconFields { emoji: None, attachment_id: Some("0f0e0d0c-0b0a-4000-8000-000000000001".into()), key_b64: Some("a2V5".into()), nonce_b64: Some("bm9uY2U=".into()) });
    assert_eq!(rows[2].icon, RoleIconFields::default(), "a server that predates the feature");
    // a cache written by an older build has no `icon` at all
    let old: RoleRow = serde_json::from_value(json!({ "role_id": "x", "name": "x", "color": null, "position": 1, "hoisted": false, "is_everyone": false, "mentionable": false })).unwrap();
    assert_eq!(old.icon, RoleIconFields::default());
}

// ── validation (API `roleIconEmojiError`, `role-icons.service.spec.ts`) ─────────────

#[test]
fn the_emoji_rule_accepts_exactly_one_emoji() {
    for e in ["🔥", "👩‍💻", "👍🏽", "🇺🇸", "1️⃣", "🏴󠁧󠁢󠁳󠁣󠁴󠁿", "❤️", "🛡️"] {
        assert_eq!((e, role_icon_emoji_error(e)), (e, None));
    }
}

#[test]
fn the_emoji_rule_refuses_text_several_emojis_a_bare_digit_whitespace_and_long_input() {
    let long = "x".repeat(ROLE_ICON_EMOJI_MAX_UNITS + 1);
    for bad in ["a", "ab", "🔥🔥", "1", "#", " ", "🔥 ", ":fire:", "<script>", "", long.as_str()] {
        assert!(role_icon_emoji_error(bad).is_some(), "{bad:?} must be refused");
    }
}

#[test]
fn the_picked_file_pre_check_is_desktops() {
    assert_eq!(role_icon_file_error("image/png", 10), None);
    assert_eq!(role_icon_file_error("image/webp", ROLE_ICON_MAX_UPLOAD_BYTES), None);
    assert_eq!(role_icon_file_error("image/svg+xml", 10), Some("Pick a PNG, JPEG, WebP or GIF image."));
    assert_eq!(role_icon_file_error("image/png", ROLE_ICON_MAX_UPLOAD_BYTES + 1), Some("That image is over 5 MB. Pick a smaller one."));
    assert_eq!(role_icon_file_error("image/png", 0), Some("That file is empty."));
}

// ── failure wording: ours, never the server's ───────────────────────────────────────

fn api(status: u16, message: &str, code: Option<&str>) -> NetError { NetError::Api { status, message: message.into(), code: code.map(Into::into), retry_after: None } }

#[test]
fn every_failure_has_our_own_wording() {
    let m = |e: NetError| role_icon_error_message(&e);
    assert_eq!(m(api(404, "Cannot PUT /v1/servers/s/roles/r/icon", None)), UNAVAILABLE_MESSAGE);
    assert_eq!(m(api(404, "", None)), UNAVAILABLE_MESSAGE);
    assert_eq!(m(api(405, "Method Not Allowed", None)), UNAVAILABLE_MESSAGE);
    assert_eq!(m(api(400, "property icon_emoji should not exist", None)), UNAVAILABLE_MESSAGE, "an old server's whitelist validation");
    assert_eq!(m(api(503, "upstream", None)), UNAVAILABLE_MESSAGE);
    assert_eq!(m(api(403, "Cannot edit a role at or above your own highest role", None)), "You can't edit this role. It must be below your highest role.");
    assert_eq!(m(api(429, "ThrottlerException: Too Many Requests", None)), "Too many changes at once. Wait a few seconds and try again.");
    assert_eq!(m(api(400, "x", Some("EMOJI_INVALID_IMAGE"))), "That file isn't an image we can use. Try a PNG, JPEG, WebP or GIF.");
    assert_eq!(m(api(400, "x", Some("EMOJI_TOO_LARGE"))), "That image is too large, even after resizing. Try a smaller or shorter one.");
    assert_eq!(m(api(400, "icon_emoji must be a single emoji", None)), "Pick a single standard emoji.");
    assert_eq!(m(NetError::Offline("dns error".into())), OFFLINE_MESSAGE);
    assert_eq!(m(NetError::Timeout), OFFLINE_MESSAGE);
    // an unrelated 404 / 500 with raw text is never passed through
    for e in [api(404, "Role not found", None), api(500, "QueryFailedError: column icon_emoji does not exist", None), NetError::Decode("bad json".into())] {
        let s = m(e);
        assert!(!s.contains("Query") && !s.contains("column") && !s.contains("Role not found") && !s.contains("bad json"), "{s}");
    }
}

// ── the engine against a fake of the routes ─────────────────────────────────────────

const SID: &str = "5e5e5e5e-0000-4000-8000-000000000001";
const ATT: &str = "0f0e0d0c-0b0a-4000-8000-0000000000aa";
const PNG: [u8; 12] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];

#[derive(Default)]
struct Fake {
    /// A server that predates the feature: no icon fields, no icon routes, a whitelist-validated PATCH.
    old: bool,
    /// The viewer's role is not above the target: every write is a 403.
    forbidden: bool,
    roles: Vec<Value>,
    log: Vec<(String, String, String)>,
    blob: Vec<u8>,
}

async fn serve(f: Arc<Mutex<Fake>>) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let f = f.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 1 << 20];
                let mut n = 0;
                loop {
                    let k = sock.read(&mut buf[n..]).await.unwrap_or(0);
                    n += k;
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let have_head = head.find("\r\n\r\n");
                    let want = head.to_lowercase().split("content-length:").nth(1).and_then(|x| x.split("\r\n").next()).and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(0);
                    if k == 0 || have_head.is_some_and(|h| n >= h + 4 + want) { break; }
                }
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let body = head.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
                let raw: Vec<u8> = buf[..n].windows(4).position(|w| w == b"\r\n\r\n").map(|h| buf[h + 4..n].to_vec()).unwrap_or_default();
                let (code, out, ct) = route(&f, port, &m, &p, &body, &raw);
                let mut resp = format!("HTTP/1.1 {code} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len()).into_bytes();
                resp.extend_from_slice(&out);
                let _ = sock.write_all(&resp).await;
            });
        }
    });
    port
}

fn route(f: &Arc<Mutex<Fake>>, port: u16, m: &str, p: &str, body: &str, raw: &[u8]) -> (u16, Vec<u8>, &'static str) {
    let mut f = f.lock().unwrap();
    f.log.push((m.into(), p.into(), body.into()));
    let j = |c: u16, v: Value| (c, v.to_string().into_bytes(), "application/json");
    let e = |c: u16, code: &str, msg: &str| j(c, json!({ "statusCode": c, "code": code, "message": msg }));
    let base = format!("/v1/servers/{SID}/roles");
    if m == "GET" && p == base { return j(200, Value::Array(f.roles.clone())); }
    if m == "GET" && p.starts_with(&format!("/v1/servers/{SID}/members")) { return j(200, json!([])); }
    if m == "POST" && p == "/v1/attachments/initiate" {
        if f.old { return e(400, "", "property purpose should not exist"); }
        return j(200, json!({ "attachment_id": ATT, "upload_url": format!("http://127.0.0.1:{port}/blob/{ATT}") }));
    }
    if m == "PUT" && p.starts_with("/blob/") { f.blob = raw.to_vec(); return j(200, json!({})); }
    if m == "POST" && p == "/v1/attachments/emoji-downloads" {
        return j(200, json!({ "urls": [{ "attachment_id": ATT, "download_url": format!("http://127.0.0.1:{port}/media/{ATT}") }] }));
    }
    if m == "GET" && p.starts_with("/media/") { return (200, f.blob.clone(), "application/octet-stream"); }
    let rid = p.strip_prefix(&format!("{base}/")).map(|r| r.trim_end_matches("/icon").to_owned());
    let Some(rid) = rid else { return e(404, "", "not found") };
    let is_icon = p.ends_with("/icon");
    if f.old && is_icon { return j(404, json!({ "message": format!("Cannot {m} {p}"), "error": "Not Found", "statusCode": 404 })); }
    if f.old && m == "PATCH" && body.contains("icon_emoji") { return e(400, "", "property icon_emoji should not exist"); }
    if f.forbidden { return e(403, "", "Cannot edit a role at or above your own highest role"); }
    let Some(r) = f.roles.iter_mut().find(|r| r["role_id"] == rid) else { return e(404, "", "Role not found") };
    match (m, is_icon) {
        ("PATCH", false) => {
            let b: Value = serde_json::from_str(body).unwrap_or_default();
            if let Some(em) = b["icon_emoji"].as_str() {
                if em.is_empty() { r["icon_emoji"] = Value::Null; } else {
                    if role_icon_emoji_error(em).is_some() { return e(400, "", "icon_emoji must be a single emoji"); }
                    r["icon_emoji"] = em.into(); r["icon_attachment_id"] = Value::Null; r["icon_key_b64"] = Value::Null; r["icon_nonce_b64"] = Value::Null;
                }
            }
            j(200, r.clone())
        }
        ("PUT", true) => {
            let b: Value = serde_json::from_str(body).unwrap_or_default();
            r["icon_emoji"] = Value::Null; r["icon_attachment_id"] = b["attachment_id"].clone(); r["icon_key_b64"] = b["key_b64"].clone(); r["icon_nonce_b64"] = b["nonce_b64"].clone();
            j(200, r.clone())
        }
        ("DELETE", true) => { for k in ["icon_emoji", "icon_attachment_id", "icon_key_b64", "icon_nonce_b64"] { r[k] = Value::Null; } j(200, r.clone()) }
        _ => e(404, "", "not found"),
    }
}

fn role_json(id: &str, name: &str, pos: i64, icon: bool) -> Value {
    let mut v = json!({ "role_id": id, "server_id": SID, "name": name, "color": -1, "position": pos, "permissions": "0", "mentionable": false, "hoisted": false, "is_everyone": false });
    if icon { for k in ["icon_emoji", "icon_attachment_id", "icon_key_b64", "icon_nonce_b64"] { v[k] = Value::Null; } v["secondary_color"] = json!(-1); }
    v
}

async fn engine_with(f: Fake) -> (Arc<Engine>, Arc<Mutex<Fake>>, tempfile::TempDir) {
    let f = Arc::new(Mutex::new(f));
    let port = serve(f.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let e = Engine::open(crate::engine::EngineConfig {
        db_path: None, db_key: [4; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: Some(dir.path().to_path_buf()),
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
    e.api.set_device_id(Some("dev-1".into()));
    (e, f, dir)
}

fn current(f: &Arc<Mutex<Fake>>) -> Fake { let g = f.lock().unwrap(); Fake { old: g.old, forbidden: g.forbidden, roles: g.roles.clone(), log: g.log.clone(), blob: g.blob.clone() } }

#[tokio::test(flavor = "multi_thread")]
async fn setting_an_emoji_then_an_image_then_clearing_round_trips_and_shows_through_the_rule() {
    let (e, f, _d) = engine_with(Fake { roles: vec![role_json("r1", "Mods", 3000, true)], ..Default::default() }).await;
    e.refresh_admin_roles(SID).await.unwrap();
    // emoji
    e.set_role_icon_emoji(SID, "r1", "🛡️").await.unwrap();
    assert_eq!(f.lock().unwrap().roles[0]["icon_emoji"], "🛡️");
    let roles = e.admin_roles(SID);
    assert_eq!(member_icon(&ids(&["r1"]), &roles), Some(RoleIcon::Emoji { emoji: "🛡️".into(), role_name: "Mods".into(), role_id: "r1".into() }));
    // image: encrypted client-side under OUR key, uploaded, registered; the fake stores the key it was sent and serves our ciphertext
    let mut png = PNG.to_vec(); png.extend_from_slice(b"pixels");
    e.set_role_icon_image(SID, "r1", &png, "image/png").await.unwrap();
    {
        let g = f.lock().unwrap();
        assert_eq!(g.roles[0]["icon_attachment_id"], ATT);
        assert!(g.roles[0]["icon_emoji"].is_null(), "an image replaces the emoji");
        assert!(g.log.iter().any(|(m, p, b)| m == "POST" && p == "/v1/attachments/initiate" && b.contains("\"purpose\":\"role_icon\"") && b.contains(SID)));
        assert!(!g.blob.windows(6).any(|w| w == b"pixels"), "the upload is ciphertext, never the plain image");
    }
    e.refresh_admin_roles(SID).await.unwrap();
    assert!(matches!(member_icon(&ids(&["r1"]), &e.admin_roles(SID)), Some(RoleIcon::Image { .. })));
    // fetched through the batch route, decrypted with the row key, cached sealed on disk; a second read works offline
    let (bytes, mime) = e.role_icon_image(SID, "r1", true).await.expect("image loads");
    assert_eq!((bytes, mime.as_str()), (png.clone(), "image/png"));
    let urls_requested = f.lock().unwrap().log.iter().filter(|(_, p, _)| p == "/v1/attachments/emoji-downloads").count();
    assert_eq!(urls_requested, 1);
    assert_eq!(e.role_icon_image(SID, "r1", false).await.map(|x| x.0), Some(png), "cache only: no network");
    assert_eq!(f.lock().unwrap().log.iter().filter(|(_, p, _)| p == "/v1/attachments/emoji-downloads").count(), 1, "served from the disk cache");
    // clear
    e.clear_role_icon(SID, "r1").await.unwrap();
    assert!(member_icon(&ids(&["r1"]), &e.admin_roles(SID)).is_none());
    assert!(e.role_icon_image(SID, "r1", false).await.is_none(), "nothing left to show");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_role_icons_shows_none_and_refuses_in_our_words() {
    let (e, f, _d) = engine_with(Fake { old: true, roles: vec![role_json("r1", "Mods", 3000, false)], ..Default::default() }).await;
    e.refresh_admin_roles(SID).await.unwrap();
    assert!(member_icon(&ids(&["r1"]), &e.admin_roles(SID)).is_none(), "no fields: no icons");
    for r in [
        e.set_role_icon_emoji(SID, "r1", "🔥").await,
        e.set_role_icon_image(SID, "r1", &PNG, "image/png").await,
        e.clear_role_icon(SID, "r1").await,
    ] {
        let msg = r.unwrap_err().to_string();
        assert!(msg.contains(UNAVAILABLE_MESSAGE), "{msg}");
        assert!(!msg.contains("Cannot ") && !msg.contains("should not exist") && !msg.contains("HTTP"), "{msg}");
    }
    assert!(current(&f).roles[0].get("icon_emoji").is_none(), "nothing was written");
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_input_is_refused_before_any_request_and_a_hierarchy_refusal_has_our_words() {
    let (e, f, _d) = engine_with(Fake { roles: vec![role_json("r1", "Mods", 3000, true)], ..Default::default() }).await;
    e.refresh_admin_roles(SID).await.unwrap();
    let before = f.lock().unwrap().log.len();
    for bad in ["a", "🔥🔥", "1", ""] { assert!(e.set_role_icon_emoji(SID, "r1", bad).await.is_err()); }
    assert!(e.set_role_icon_image(SID, "r1", &[], "image/png").await.is_err());
    assert!(e.set_role_icon_image(SID, "r1", &PNG, "image/svg+xml").await.is_err());
    assert!(e.set_role_icon_image(SID, "r1", &vec![0u8; ROLE_ICON_MAX_UPLOAD_BYTES + 1], "image/png").await.is_err());
    assert!(e.set_role_icon_emoji(SID, "nope", "🔥").await.is_err(), "an unknown role");
    assert_eq!(f.lock().unwrap().log.len(), before, "no request was made");
    f.lock().unwrap().forbidden = true;
    let msg = e.set_role_icon_emoji(SID, "r1", "🔥").await.unwrap_err().to_string();
    assert!(msg.contains("You can't edit this role. It must be below your highest role."), "{msg}");
}

#[tokio::test(flavor = "multi_thread")]
async fn everyone_cannot_get_an_icon_and_a_foreign_ciphertext_never_shows() {
    let mut ev = role_json("ev", "@everyone", 0, true);
    ev["is_everyone"] = true.into();
    let (e, f, _d) = engine_with(Fake { roles: vec![ev, role_json("r1", "Mods", 3000, true)], ..Default::default() }).await;
    e.refresh_admin_roles(SID).await.unwrap();
    assert!(e.set_role_icon_emoji(SID, "ev", "🔥").await.is_err());
    // the row says there is an image, but the object does not decrypt under the row key: no image, no crash, nothing cached
    {
        let mut g = f.lock().unwrap();
        g.roles[1]["icon_attachment_id"] = ATT.into(); g.roles[1]["icon_key_b64"] = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(); g.roles[1]["icon_nonce_b64"] = "AAAAAAAAAAAAAAAA".into();
        g.blob = b"not an encrypted icon".to_vec();
    }
    e.refresh_admin_roles(SID).await.unwrap();
    assert!(e.role_icon_image(SID, "r1", true).await.is_none());
    assert!(e.role_icon_image(SID, "r1", false).await.is_none(), "a bad object is never kept");
}
