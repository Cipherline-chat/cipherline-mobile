//! FFI for the srv-verify lane: channel icon + Call-names policy (G46/G48). Own file so it merges cleanly.
use super::{join, ClEngine, ClError};
use cl_sync::call_naming as cn;

#[derive(uniffi::Record, Clone)]
pub struct CallNamingFfi {
    /// `host` | `numbered` | `fixed` | `template`
    pub style: String,
    pub fixed_name: String,
    pub template: String,
    pub game_replace: bool,
    pub starter_can_rename: bool,
    pub locked: bool,
}

#[derive(uniffi::Record)]
pub struct CallNamePreviewFfi { pub start: String, pub while_playing: Option<String> }

fn to_ffi(n: cn::CallNaming) -> CallNamingFfi {
    CallNamingFfi { style: n.style, fixed_name: n.fixed_name.unwrap_or_default(), template: n.template.unwrap_or_default(), game_replace: n.game_replace, starter_can_rename: n.starter_can_rename, locked: n.locked }
}
pub(crate) fn from_ffi(n: &CallNamingFfi) -> cn::CallNaming {
    cn::CallNaming { style: n.style.clone(), fixed_name: Some(n.fixed_name.clone()), template: Some(n.template.clone()), game_replace: n.game_replace, starter_can_rename: n.starter_can_rename, locked: n.locked }
}

/// Settings default (`host` style, game replaces the title, starter can rename, not locked).
#[uniffi::export]
pub fn call_naming_default() -> CallNamingFfi { to_ffi(cn::CallNaming::default()) }

/// Error under the form, `None` when savable.
#[uniffi::export]
pub fn call_naming_form_error(d: CallNamingFfi) -> Option<String> { cn::form_error(&from_ffi(&d)) }

#[uniffi::export]
pub fn call_naming_equal(a: CallNamingFfi, b: CallNamingFfi) -> bool { cn::equal(&from_ffi(&a), &from_ffi(&b)) }

/// "Example: Alex's Call → Elden Ring while playing Elden Ring".
#[uniffi::export]
pub fn call_naming_preview(d: CallNamingFfi, host: String, channel: String, game: String) -> CallNamePreviewFfi {
    let (start, while_playing) = cn::preview(&from_ffi(&d), &host, &channel, &game);
    CallNamePreviewFfi { start, while_playing }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The channel's current Call-names policy from the cached layout (defaults when absent).
    pub fn channel_call_naming(&self, server_id: String, channel_id: String) -> CallNamingFfi {
        let raw = self.engine.server_layout(&server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)).and_then(|c| c.call_naming);
        to_ffi(cn::normalize(raw.as_ref()))
    }

    /// Send the channel's icon (`""` clears, `None` untouched) and Call-names policy (`None` untouched; defaults
    /// should not be sent for a new channel — the caller decides).
    pub async fn patch_channel_extras(&self, server_id: String, channel_id: String, icon_name: Option<String>, call_naming: Option<CallNamingFfi>) -> Result<(), ClError> {
        let e = self.engine.clone();
        let naming = call_naming.map(|n| cn::payload(&from_ffi(&n)));
        self.rt.spawn(async move { e.patch_channel_extras(&server_id, &channel_id, icon_name.as_deref(), naming).await }).await.map_err(join)??;
        Ok(())
    }
}
