//! FFI for the channel-create lane: create a channel / category WITH all of its settings in one submit
//! (create = the settings form on an unsaved item), and the one "Add" menu every + opens.
use super::srv_admin::OverrideFfi;
use super::srv_verify::{from_ffi, CallNamingFfi};
use super::{join, ClEngine, ClError};
use cl_sync::call_naming as cn;
use cl_sync::server_admin as sa;

/// The create form's draft (see `sa::NewChannel`).
#[derive(uniffi::Record)]
pub struct NewChannelFfi {
    pub name: String,
    /// `text` | `huddle`
    pub kind: String,
    pub category_id: Option<String>,
    pub topic: Option<String>,
    pub icon_name: Option<String>,
    pub member_limit: Option<u32>,
    pub max_calls: Option<u32>,
    pub end_call_when_starter_leaves: bool,
    /// None = the defaults (not sent).
    pub call_naming: Option<CallNamingFfi>,
    pub overrides: Vec<OverrideFfi>,
    /// Text channels: slowmode seconds (0 = off).
    #[uniffi(default = 0)]
    pub slowmode_seconds: u32,
    /// Text channels: age-restricted (18+).
    #[uniffi(default = false)]
    pub age_restricted: bool,
}

/// A new category / sub-category with its settings (see `sa::NewCategory`).
#[derive(uniffi::Record)]
pub struct NewCategoryFfi {
    pub name: String,
    pub kind: String,
    pub parent_id: Option<String>,
    pub icon_name: Option<String>,
    pub header_style: Option<String>,
    pub header_color: Option<String>,
    pub overrides: Vec<OverrideFfi>,
}

/// What a create left behind. `id` = the new channel / category. `exposed`: the privacy restriction did
/// not land and the rollback failed — it exists, visible to every member (say so, open its settings).
/// `not_applied`: settings it exists without, in words. A rolled-back create is an `Err`.
#[derive(uniffi::Record)]
pub struct CreateOutcomeFfi {
    pub id: String,
    pub exposed: bool,
    pub not_applied: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct CreateEntryFfi {
    /// `channel` | `calls_channel` | `category` | `calls_category` | `subcategory` | `divider` | `calls_divider`
    pub action: String,
    pub label: String,
    /// The category it goes in (pre-selected in the form).
    pub container: Option<String>,
}

fn ov(o: OverrideFfi) -> sa::Override { sa::Override { target_kind: o.target_kind, target_id: o.target_id, allow: o.allow, deny: o.deny } }

fn outcome(o: sa::ChannelCreateOutcome) -> CreateOutcomeFfi {
    CreateOutcomeFfi { id: o.channel_id.unwrap_or_default(), exposed: o.exposed, not_applied: o.not_applied }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Create a channel with every setting of its settings page (overrides, icon, topic, call limits,
    /// call names). Its first key is minted for the final audience. Err = nothing exists.
    pub async fn create_channel_full(&self, server_id: String, spec: NewChannelFfi) -> Result<CreateOutcomeFfi, ClError> {
        let s = sa::NewChannel {
            name: spec.name, kind: spec.kind, category_id: spec.category_id, topic: spec.topic, icon_name: spec.icon_name,
            member_limit: spec.member_limit, max_calls: spec.max_calls, end_call_when_starter_leaves: spec.end_call_when_starter_leaves,
            call_naming: spec.call_naming.map(|n| cn::payload(&from_ffi(&n))),
            overrides: spec.overrides.into_iter().map(ov).collect(),
            slowmode_seconds: spec.slowmode_seconds, age_restricted: spec.age_restricted,
        };
        let e = self.engine.clone();
        let o = self.rt.spawn(async move { e.create_channel_full(&server_id, &s).await }).await.map_err(join)??;
        Ok(outcome(o))
    }

    /// Create a category / sub-category with its permissions (and icon / divider look).
    pub async fn create_category_full(&self, server_id: String, spec: NewCategoryFfi) -> Result<CreateOutcomeFfi, ClError> {
        let s = sa::NewCategory {
            name: spec.name, kind: spec.kind, parent_id: spec.parent_id, icon_name: spec.icon_name,
            header_style: spec.header_style, header_color: spec.header_color,
            overrides: spec.overrides.into_iter().map(ov).collect(),
        };
        let e = self.engine.clone();
        let o = self.rt.spawn(async move { e.create_category_full(&server_id, &s).await }).await.map_err(join)??;
        Ok(outcome(o))
    }

    /// The "Add" menu for `where_key`: `top` (server header / empty list / Organise), `calls` (the Calls
    /// header), or `cat:<id>` (any category / sub-category / Calls category's +). Empty = no permission
    /// (hide the +); one entry = the + may go straight to it.
    pub fn create_menu(&self, server_id: String, where_key: String) -> Vec<CreateEntryFfi> {
        let manage = self.engine.can_manage_channels(&server_id);
        let layout = self.engine.server_layout(&server_id);
        let supported = layout.as_ref().map(|l| l.layout_supported).unwrap_or(false);
        let w = match where_key.as_str() {
            "top" => sa::CreateWhere::Top,
            "calls" => sa::CreateWhere::Calls,
            k => {
                let id = k.strip_prefix("cat:").or_else(|| k.strip_prefix("sub:")).or_else(|| k.strip_prefix("hcat:")).unwrap_or(k);
                let Some(c) = layout.as_ref().and_then(|l| l.categories.iter().find(|c| c.category_id == id)) else { return vec![] };
                let sub = c.parent_category_id.as_deref().is_some_and(|p| p != c.category_id && layout.as_ref().is_some_and(|l| l.categories.iter().any(|x| x.category_id == p)));
                sa::CreateWhere::Category { id: &c.category_id, calls: c.kind == "huddle", sub }
            }
        };
        sa::create_menu(w, manage, supported).into_iter().map(|e| CreateEntryFfi { action: e.action.into(), label: e.label.into(), container: e.container }).collect()
    }
}
