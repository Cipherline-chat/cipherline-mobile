//! GRADIENT role colours (desktop `utils/roleStyle.ts` `roleSecondaryHex` / `buildMemberRoleSecondary` /
//! `roleNameStyle` / `roleSwatchBackground`, role editor "Gradient" card in `RoleDisplayEditor.tsx`; API
//! `UpdateRoleDto.secondary_color`, monorepo commit 717ce4925).
//!
//! A role with BOTH a `color` and a different `secondary_color` paints member names as a LEFT-TO-RIGHT text gradient
//! (primary → secondary). The member's gradient end is the secondary colour of their highest COLOURED role (the same
//! role their solid name colour comes from). Where it shows on desktop: chat author names, the member list, the role
//! editor's preview; role swatches (dots / chips) use a 135° gradient. The phones apply each stop through their own
//! readable-name-colour step (Light themes darken it), and high-contrast themes get the solid primary.
//! Every field is optional: a server that predates the feature sends none, and everything degrades to the solid colour.
use std::collections::HashMap;

use cl_net::NetError;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::server_mod::RoleRow;
use crate::{Result, SyncError};

pub const UNAVAILABLE_MESSAGE: &str = "Gradient role colours aren\u{2019}t available on this Cipherline server yet.";
/// Desktop role editor copy (verbatim).
pub const GRADIENT_HINT_ON: &str = "Member names fade from the role color into a second color.";
pub const GRADIENT_HINT_NO_PRIMARY: &str = "Pick a role color first, then add a second one.";

/// `secondary_color` off the wire as `#rrggbb`: a packed 0..=0xFFFFFF int (or a legacy hex string); -1 / absent = none.
pub fn secondary_of_json(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Number(n) => n.as_i64().filter(|c| (0..=0xff_ffff).contains(c)).map(|c| format!("#{c:06x}")),
        Value::String(s) => crate::server_admin::role_color_from_hex(s).map(|c| format!("#{c:06x}")),
        _ => None,
    }
}

/// Desktop `roleSecondaryHex`: the gradient END as `#rrggbb`, or `None` when the role is solid: no primary colour,
/// no / invalid secondary, or the two are the same colour.
pub fn secondary_hex(primary: Option<&str>, secondary: Option<&str>) -> Option<String> {
    let p = primary?.to_ascii_lowercase();
    let s = secondary?.to_ascii_lowercase();
    (p != s).then_some(s)
}

/// The same rule on the admin model's packed ints (`color` -1 = none).
pub fn secondary_hex_packed(color: i64, secondary: Option<i64>) -> Option<String> {
    let p = crate::server_admin::role_color_hex(color);
    let s = secondary.filter(|c| (0..=0xff_ffff).contains(c)).map(|c| format!("#{c:06x}"));
    secondary_hex(p.as_deref(), s.as_deref())
}

/// The member's gradient end: the secondary of their highest-position COLOURED role (never @everyone; desktop
/// `topColoredRole`, the same role `top_color` reads), when that role has a distinct one.
pub fn member_secondary(role_ids: &[String], roles: &[RoleRow]) -> Option<String> {
    let top = roles.iter().filter(|r| !r.is_everyone && r.color.is_some() && role_ids.contains(&r.role_id)).max_by_key(|r| r.position)?;
    secondary_hex(top.color.as_deref(), top.secondary_color.as_deref())
}

/// Role editor "Gradient" toggle ON (desktop `onGradientToggle`): start from the NEXT palette colour after the primary so
/// the gradient shows at once (the third preset when that would equal the primary). `palette` is the editor's presets.
pub fn gradient_start(primary_hex: &str, palette: &[&str]) -> Option<String> {
    if palette.is_empty() { return None; }
    let p = primary_hex.to_ascii_lowercase();
    let idx = palette.iter().position(|c| c.eq_ignore_ascii_case(&p));
    let next = palette[idx.map(|i| (i + 1) % palette.len()).unwrap_or(0)];
    let pick = if next.eq_ignore_ascii_case(&p) { palette.get(2).copied().unwrap_or(next) } else { next };
    Some(pick.to_ascii_lowercase())
}

/// A role-editor write failure in our words (old server's whitelist 400 / 404 / 503 → "not available yet").
pub fn error_message(e: &NetError) -> String {
    match e {
        NetError::Api { status: 400, message, .. } if message.contains("should not exist") => UNAVAILABLE_MESSAGE.into(),
        NetError::Api { status: 404 | 405 | 503, .. } => UNAVAILABLE_MESSAGE.into(),
        NetError::Api { status: 403, .. } => "You can't edit this role. It must be below your highest role.".into(),
        NetError::Api { status: 429, .. } => "Too many changes at once. Wait a few seconds and try again.".into(),
        NetError::Offline(_) | NetError::Timeout => "Couldn't reach the server. Check your connection and try again.".into(),
        _ => "Could not update the role. Try again.".into(),
    }
}

impl Engine {
    /// userId → gradient end `#rrggbb`, for every member of the server whose colour role has one (chat author names).
    pub fn member_role_secondary_colors(&self, server_id: &str) -> HashMap<String, String> {
        let Some(r) = self.roster_cached(server_id) else { return HashMap::new() };
        if !r.roles.iter().any(|ro| ro.secondary_color.is_some()) { return HashMap::new(); }
        // Same pick as `member_role_colors` (the role the solid name colour comes from), then its own secondary.
        r.members.iter().filter_map(|m| {
            let top = r.roles.iter().filter(|ro| m.role_ids.contains(&ro.role_id) && ro.color.is_some()).max_by_key(|ro| ro.position)?;
            Some((m.user_id.clone(), secondary_hex(top.color.as_deref(), top.secondary_color.as_deref())?))
        }).collect()
    }

    /// Set (`Some(#rrggbb)`) or clear (`None`, sends -1) a role's gradient end. Optimistic on the admin roles cache, rolled
    /// back on failure (like `update_role`).
    pub async fn set_role_secondary_color(&self, server_id: &str, role_id: &str, hex: Option<&str>) -> Result<()> {
        let packed: i64 = match hex {
            Some(h) => crate::server_admin::role_color_from_hex(h).ok_or_else(|| SyncError::State("Pick a valid color.".into()))?,
            None => -1,
        };
        let before = self.admin_roles(server_id);
        let mut next = before.clone();
        if let Some(r) = next.iter_mut().find(|r| r.role_id == role_id) {
            if r.is_everyone { return Err(SyncError::State("The @everyone role can't have a gradient.".into())); }
            r.secondary_color = (packed >= 0).then_some(packed);
        }
        self.put_roles_pub(server_id, &next);
        match self.api.request::<Value>(cl_net::reqwest::Method::PATCH, &format!("/servers/{server_id}/roles/{role_id}"), Some(&json!({ "secondary_color": packed })), true).await {
            Ok(_) => { let _ = self.refresh_roster(server_id, true).await; Ok(()) }
            Err(e) => { self.put_roles_pub(server_id, &before); Err(SyncError::State(error_message(&e))) }
        }
    }
}

#[cfg(test)]
#[path = "role_gradient_tests.rs"]
mod tests;
