//! FFI for lane desktop-gaps: SLOWMODE + AGE-RESTRICTED channels (`cl_sync::channel_moderation`) and GRADIENT role
//! colours (`cl_sync::role_gradient`). Logic lives in core; this only converts types. A separate file so it merges cleanly.
use std::collections::HashMap;

use cl_sync::channel_moderation as cm;
use cl_sync::role_gradient as rg;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct SlowmodeOptionFfi {
    pub seconds: u32,
    /// "Off", "5 seconds", "1 minute", …
    pub label: String,
}

/// What the thread's header / composer show for a channel.
#[derive(uniffi::Record)]
pub struct ChannelModerationFfi {
    /// The channel's slowmode (0 = off), whoever you are.
    pub slowmode_seconds: u32,
    /// The slowmode that applies to YOU (0 when off or you are exempt: Manage Messages / Manage Channels).
    pub effective_seconds: u32,
    pub exempt: bool,
    /// Header chip text ("30s", "2m", "1h"); empty when off.
    pub chip: String,
    /// Header chip description ("Slowmode: 30 seconds between messages (you are exempt)").
    pub chip_title: String,
    pub age_restricted: bool,
    /// Age-restricted and not yet confirmed by this account.
    pub age_gated: bool,
}

/// Desktop's wording, once (the apps draw it).
#[derive(uniffi::Record)]
pub struct ModerationCopyFfi {
    pub slowmode_hint: String,
    pub age_restricted_hint: String,
    pub gate_title: String,
    pub gate_body: String,
    pub gate_confirm: String,
    pub gradient_hint_on: String,
    pub gradient_hint_no_primary: String,
}

#[uniffi::export]
pub fn moderation_copy() -> ModerationCopyFfi {
    ModerationCopyFfi {
        slowmode_hint: cm::SLOWMODE_HINT.into(), age_restricted_hint: cm::AGE_RESTRICTED_HINT.into(),
        gate_title: cm::AGE_GATE_TITLE.into(), gate_body: cm::AGE_GATE_BODY.into(), gate_confirm: cm::AGE_GATE_CONFIRM.into(),
        gradient_hint_on: rg::GRADIENT_HINT_ON.into(), gradient_hint_no_primary: rg::GRADIENT_HINT_NO_PRIMARY.into(),
    }
}

/// The slowmode ladder in display order (0 = Off first).
#[uniffi::export]
pub fn slowmode_options() -> Vec<SlowmodeOptionFfi> {
    cm::SLOWMODE_OPTIONS_SECONDS.iter().map(|s| SlowmodeOptionFfi { seconds: *s, label: cm::slowmode_label(*s) }).collect()
}

#[uniffi::export]
pub fn slowmode_label(seconds: u32) -> String { cm::slowmode_label(seconds) }

/// "0:23", "12:05", "1:02:00".
#[uniffi::export]
pub fn format_countdown(ms: u64) -> String { cm::format_countdown(ms) }

/// Role editor: the gradient end the toggle starts with (the next palette colour after the primary).
#[uniffi::export]
pub fn gradient_start(primary_hex: String, palette: Vec<String>) -> Option<String> {
    let p: Vec<&str> = palette.iter().map(String::as_str).collect();
    rg::gradient_start(&primary_hex, &p)
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The channel's slowmode / 18+ state for the thread (None = not a cached server channel).
    pub fn channel_moderation(&self, channel_id: String) -> Option<ChannelModerationFfi> {
        let c = self.engine.cached_channel(&channel_id)?;
        let secs = if c.kind == "text" { c.slowmode_seconds } else { 0 };
        let exempt = cm::is_slowmode_exempt(c.my_permissions.parse().unwrap_or(0));
        Some(ChannelModerationFfi {
            slowmode_seconds: secs,
            effective_seconds: cm::effective_slowmode(&c),
            exempt,
            chip: if secs > 0 { cm::slowmode_short(secs) } else { String::new() },
            chip_title: if secs > 0 { format!("Slowmode: {} between messages{}", cm::slowmode_label(secs).to_lowercase(), if exempt { " (you are exempt)" } else { "" }) } else { String::new() },
            age_restricted: c.age_restricted,
            age_gated: cm::is_age_gated(&c),
        })
    }

    /// Milliseconds before you may send another message here (0 = now). Poll ~1/s while the channel has slowmode.
    pub fn slowmode_left_ms(&self, channel_id: String) -> u64 { self.engine.slowmode_left_ms(&channel_id) }

    pub fn channel_age_gated(&self, channel_id: String) -> bool { self.engine.channel_age_gated(&channel_id) }

    /// "I'm 18 or older, continue" — one confirmation per account; every age-restricted channel opens. Err = shown on the gate.
    pub async fn confirm_age_gate(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.confirm_age_gate().await }).await.map_err(join)??)
    }

    /// Change a text channel's slowmode (one of `slowmode_options`) and/or age restriction; `None` = untouched.
    pub async fn set_channel_moderation(&self, server_id: String, channel_id: String, slowmode_seconds: Option<u32>, age_restricted: Option<bool>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.set_channel_moderation(&server_id, &channel_id, slowmode_seconds, age_restricted).await }).await.map_err(join)??)
    }

    /// userId → gradient end `#rrggbb` for chat author names (members whose colour role has one).
    pub fn member_role_secondary_colors(&self, server_id: String) -> HashMap<String, String> {
        self.engine.member_role_secondary_colors(&server_id)
    }

    /// Set (`Some("#rrggbb")`) or clear (`None`) a role's gradient end.
    pub async fn set_role_secondary_color(&self, server_id: String, role_id: String, hex: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.set_role_secondary_color(&server_id, &role_id, hex.as_deref()).await }).await.map_err(join)??)
    }
}
