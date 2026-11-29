//! Gradient role colours: desktop `roleStyle.test.ts` (`roleSecondaryHex`, `buildMemberRoleSecondary`) case by case, the
//! wire decode from the real role entity shape (API 717ce4925: `secondary_color` int, -1 = none), and the editor's toggle.
use super::*;
use crate::server_admin::AdminRole;
use crate::server_mod::parse_roles;

fn row(id: &str, pos: i64, color: Option<&str>, sec: Option<&str>) -> RoleRow {
    RoleRow { role_id: id.into(), name: id.into(), position: pos, color: color.map(Into::into), secondary_color: sec.map(Into::into), ..Default::default() }
}
fn ids(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

#[test]
fn secondary_only_with_a_primary_and_a_different_colour() {
    assert_eq!(secondary_hex(Some("#ff0000"), Some("#0000ff")).as_deref(), Some("#0000ff"));
    assert_eq!(secondary_hex(None, Some("#0000ff")), None, "no primary colour = no gradient");
    assert_eq!(secondary_hex(Some("#ff0000"), None), None);
    assert_eq!(secondary_hex(Some("#FF0000"), Some("#ff0000")), None, "same colour = solid");
    assert_eq!(secondary_hex_packed(0xff0000, Some(0x0000ff)).as_deref(), Some("#0000ff"));
    assert_eq!(secondary_hex_packed(-1, Some(0x0000ff)), None);
    assert_eq!(secondary_hex_packed(0xff0000, Some(-1)), None);
    assert_eq!(secondary_hex_packed(0xff0000, Some(0x1000000)), None, "out of range");
    assert_eq!(secondary_hex_packed(0x00ff00, Some(0)).as_deref(), Some("#000000"), "black is a real colour");
}

#[test]
fn decodes_the_wire_shape_with_and_without_the_field() {
    let v = serde_json::json!([
        { "role_id": "a", "name": "Grad", "color": 16711680, "secondary_color": 255, "position": 3, "is_everyone": false },
        { "role_id": "b", "name": "Solid", "color": 65280, "secondary_color": -1, "position": 2, "is_everyone": false },
        { "role_id": "c", "name": "Old", "color": 65280, "position": 1, "is_everyone": false },
    ]);
    let r = parse_roles(&v);
    assert_eq!(r[0].secondary_color.as_deref(), Some("#0000ff"));
    assert_eq!(r[1].secondary_color, None);
    assert_eq!(r[2].secondary_color, None, "a server that predates gradients");
    assert_eq!(secondary_of_json(Some(&serde_json::json!("#00FF00"))).as_deref(), Some("#00ff00"), "legacy hex string");
    // An old cache row (no field) still loads.
    let old: RoleRow = serde_json::from_str(r#"{"role_id":"x","name":"x","color":null,"position":1,"hoisted":false,"is_everyone":false,"mentionable":false}"#).unwrap();
    assert_eq!(old.secondary_color, None);
    let old: AdminRole = serde_json::from_str(r#"{"role_id":"x","name":"x","color":-1,"position":1,"permissions":0,"mentionable":false,"hoisted":false,"is_everyone":false}"#).unwrap();
    assert_eq!(old.secondary_color, None);
}

#[test]
fn the_member_gradient_comes_from_their_highest_coloured_role() {
    let roles = vec![
        RoleRow { role_id: "ev".into(), is_everyone: true, color: Some("#111111".into()), secondary_color: Some("#222222".into()), ..Default::default() },
        row("top-uncoloured", 9, None, Some("#00ff00")),
        row("mid-grad", 5, Some("#ff0000"), Some("#0000ff")),
        row("low-solid", 1, Some("#00ff00"), None),
    ];
    assert_eq!(member_secondary(&ids(&["top-uncoloured", "mid-grad", "low-solid"]), &roles).as_deref(), Some("#0000ff"), "an uncoloured higher role is skipped");
    assert_eq!(member_secondary(&ids(&["low-solid"]), &roles), None, "a solid colour role = no gradient");
    assert_eq!(member_secondary(&ids(&["ev"]), &roles), None, "@everyone never paints a name");
    assert_eq!(member_secondary(&ids(&[]), &roles), None);
    // A lower role's gradient does not leak onto a member whose TOP colour role is solid (desktop topColoredRole).
    let roles2 = vec![row("solid-top", 9, Some("#00ff00"), None), row("grad-low", 1, Some("#ff0000"), Some("#0000ff"))];
    assert_eq!(member_secondary(&ids(&["solid-top", "grad-low"]), &roles2), None);
}

#[test]
fn turning_the_gradient_on_starts_from_the_next_palette_colour() {
    let p = ["#1abc9c", "#2ecc71", "#3498db", "#9b59b6"];
    assert_eq!(gradient_start("#1abc9c", &p).as_deref(), Some("#2ecc71"));
    assert_eq!(gradient_start("#9B59B6", &p).as_deref(), Some("#1abc9c"), "wraps");
    assert_eq!(gradient_start("#123456", &p).as_deref(), Some("#1abc9c"), "a custom primary starts at the first preset");
    assert_eq!(gradient_start("#1abc9c", &["#1abc9c"]).as_deref(), Some("#1abc9c"), "a one-colour palette cannot do better");
    assert_eq!(gradient_start("#1abc9c", &[]), None);
}

#[test]
fn write_failures_are_in_our_words() {
    let api = |status: u16, msg: &str| cl_net::NetError::Api { status, message: msg.into(), code: None, retry_after: None };
    assert_eq!(error_message(&api(400, "property secondary_color should not exist")), UNAVAILABLE_MESSAGE);
    assert_eq!(error_message(&api(403, "Cannot edit a role at or above your own highest role")), "You can't edit this role. It must be below your highest role.");
    assert!(!error_message(&api(500, "QueryFailedError")).contains("Query"));
}
