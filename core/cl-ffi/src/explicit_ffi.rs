//! FFI for explicit images (core `cl_sync::explicit`, owner decision D3a). Viewers call only the PURE functions here
//! (`explicit_view`, `explicit_label_of`, settings, the rule line): none of them loads the model. The sender's labelling and the
//! shared-picture refusals happen inside the core's send / upload paths (outbox, `set_profile_image`, emoji / sticker adders ...),
//! so the apps add no classification code of their own; `explicit_blocked_staged` is the one sender call (the Block pre-check).
use cl_sync::explicit as x;

use super::{join, ClEngine};

#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExplicitModeFfi { Off, Servers, Everywhere }
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExplicitLevelFfi { Standard, Strict }
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExplicitActionFfi { Blur, Block }
/// The server's verified ask for a channel.
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExplicitServerActionFfi { Blur, Block }
/// How to render one picture / sticker / GIF.
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExplicitViewFfi {
    /// As it is.
    Show,
    /// Blurred under "Possibly explicit · Show"; a tap reveals it (for this session).
    Blur,
    /// Opaque "Explicit image hidden" cover, no Show.
    Block,
}

#[derive(uniffi::Record, Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExplicitSettingsFfi { pub mode: ExplicitModeFfi, pub level: ExplicitLevelFfi, pub action: ExplicitActionFfi }

/// Every user-facing string, identical to desktop (so neither app hard-codes copy).
#[derive(uniffi::Record)]
pub struct ExplicitCopyFfi {
    pub show_label: String,
    pub show: String,
    pub blocked_label: String,
    pub settings_title: String,
    pub settings_intro: String,
    pub where_title: String,
    pub where_detail: String,
    pub action_title: String,
    pub action_detail: String,
    pub level_title: String,
    pub level_detail: String,
    pub mode_off: String,
    pub mode_servers: String,
    pub mode_everywhere: String,
    pub action_blur: String,
    pub action_block: String,
    pub level_standard: String,
    pub level_strict: String,
    pub not_sent_title: String,
    pub picture_not_used_title: String,
    pub identity_refusal: String,
    pub unavailable_notice: String,
    /// The Live-event name the engine emits for the one-time notice.
    pub unavailable_event: String,
}

fn to_settings(s: &ExplicitSettingsFfi, keep_profile: bool) -> x::Settings {
    x::Settings {
        mode: match s.mode { ExplicitModeFfi::Off => x::Mode::Off, ExplicitModeFfi::Servers => x::Mode::Servers, ExplicitModeFfi::Everywhere => x::Mode::Everywhere },
        level: match s.level { ExplicitLevelFfi::Standard => x::Level::Standard, ExplicitLevelFfi::Strict => x::Level::Strict },
        action: match s.action { ExplicitActionFfi::Blur => x::Action::Blur, ExplicitActionFfi::Block => x::Action::Block },
        blur_profile_images: keep_profile,
    }
}

fn from_settings(s: &x::Settings) -> ExplicitSettingsFfi {
    ExplicitSettingsFfi {
        mode: match s.mode { x::Mode::Off => ExplicitModeFfi::Off, x::Mode::Servers => ExplicitModeFfi::Servers, x::Mode::Everywhere => ExplicitModeFfi::Everywhere },
        level: match s.level { x::Level::Standard => ExplicitLevelFfi::Standard, x::Level::Strict => ExplicitLevelFfi::Strict },
        action: match s.action { x::Action::Blur => ExplicitActionFfi::Blur, x::Action::Block => ExplicitActionFfi::Block },
    }
}

fn server(a: Option<x::ServerAction>) -> Option<ExplicitServerActionFfi> {
    a.map(|a| match a { x::ServerAction::Blur => ExplicitServerActionFfi::Blur, x::ServerAction::Block => ExplicitServerActionFfi::Block })
}

/// The render decision for a message's content (an attachment picture, a sticker, a KLIPY GIF): reads the SENDER's label only.
/// `in_server`: the thread is a server channel. `server_action`: from `explicit_server_action` for that channel. Pure.
#[uniffi::export]
pub fn explicit_view(content_json: String, settings: ExplicitSettingsFfi, in_server: bool, server_action: Option<ExplicitServerActionFfi>) -> ExplicitViewFfi {
    let label = x::label_of_json(&content_json);
    if label.is_none() { return ExplicitViewFfi::Show; }
    let sa = server_action.map(|a| match a { ExplicitServerActionFfi::Blur => x::ServerAction::Blur, ExplicitServerActionFfi::Block => x::ServerAction::Block });
    match x::view_for(label, &to_settings(&settings, true), if in_server { x::Scope::Server } else { x::Scope::Dm }, sa) {
        x::View::Show => ExplicitViewFfi::Show,
        x::View::Blur => ExplicitViewFfi::Blur,
        x::View::Block => ExplicitViewFfi::Block,
    }
}

/// The label a content carries: "explicit" | "suggestive" | None. Pure.
#[uniffi::export]
pub fn explicit_label_of(content_json: String) -> Option<String> { x::label_of_json(&content_json).map(|l| l.as_str().to_owned()) }

/// The D3a baseline (Strict, Everywhere, Blur).
#[uniffi::export]
pub fn explicit_default_settings() -> ExplicitSettingsFfi { from_settings(&x::DEFAULT_SETTINGS) }

#[uniffi::export]
pub fn explicit_copy() -> ExplicitCopyFfi {
    use x::copy as c;
    ExplicitCopyFfi {
        show_label: c::SHOW_LABEL.into(), show: c::SHOW.into(), blocked_label: c::BLOCKED_LABEL.into(),
        settings_title: c::SETTINGS_TITLE.into(), settings_intro: c::SETTINGS_INTRO.into(),
        where_title: c::WHERE_TITLE.into(), where_detail: c::WHERE_DETAIL.into(),
        action_title: c::ACTION_TITLE.into(), action_detail: c::ACTION_DETAIL.into(),
        level_title: c::LEVEL_TITLE.into(), level_detail: c::LEVEL_DETAIL.into(),
        mode_off: c::MODE_OFF.into(), mode_servers: c::MODE_SERVERS.into(), mode_everywhere: c::MODE_EVERYWHERE.into(),
        action_blur: c::ACTION_BLUR.into(), action_block: c::ACTION_BLOCK.into(),
        level_standard: c::LEVEL_STANDARD.into(), level_strict: c::LEVEL_STRICT.into(),
        not_sent_title: c::NOT_SENT_TITLE.into(), picture_not_used_title: c::IDENTITY_IMAGE_REFUSAL_TITLE.into(),
        identity_refusal: c::IDENTITY_IMAGE_REFUSAL.into(), unavailable_notice: c::UNAVAILABLE_NOTICE.into(),
        unavailable_event: x::engine_ext::UNAVAILABLE_EVENT.into(),
    }
}

/// How many times this process has parsed the model (tests: a viewer screen must leave it unchanged).
#[uniffi::export]
pub fn explicit_model_load_count() -> u64 { x::model::load_count() as u64 }

/// Drop the loaded weights (call on background / memory warning). Harmless when none are loaded.
#[uniffi::export]
pub fn explicit_release_model() { x::release_model() }

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// The viewer's settings (the baseline until the person changes one).
    pub fn explicit_settings(&self) -> ExplicitSettingsFfi { from_settings(&self.engine.explicit_settings()) }

    /// Store a change (desktop's record shape; backed up like desktop's).
    pub fn set_explicit_settings(&self, settings: ExplicitSettingsFfi) -> Result<(), super::ClError> {
        let keep = self.engine.explicit_settings().blur_profile_images;
        Ok(self.engine.set_explicit_settings(&to_settings(&settings, keep))?)
    }

    /// The server's verified ask for a channel (None outside a server / no verified rule).
    pub fn explicit_server_action(&self, server_id: Option<String>, channel_id: Option<String>) -> Option<ExplicitServerActionFfi> {
        server(self.engine.explicit_server_action(server_id.as_deref(), channel_id.as_deref()))
    }

    /// The members' "rules in this channel" line for the server's explicit-image rule, or None.
    pub fn explicit_rule_line(&self, server_id: Option<String>, channel_id: Option<String>) -> Option<String> {
        self.engine.explicit_rule_line(server_id.as_deref(), channel_id.as_deref()).map(str::to_owned)
    }

    /// Block-server pre-check before a send (desktop `gateBlockedUploads`): of the staged files, the NAMES this device labels
    /// 'explicit' (empty when the channel does not block; nothing is scored then). Keep the draft; drop only those files; show
    /// `explicit_blocked_message(names)` under "Not sent". Runs off the UI thread.
    pub async fn explicit_blocked_staged(&self, conversation_id: String, paths: Vec<String>, names: Vec<String>, mimes: Vec<String>) -> Result<Vec<String>, super::ClError> {
        let e = self.engine.clone();
        let files: Vec<(String, String, String)> = paths.into_iter().zip(names).zip(mimes).map(|((p, n), m)| (p, n, m)).collect();
        Ok(self.rt.spawn(async move { e.explicit_blocked_staged(&conversation_id, files).await }).await.map_err(join)?)
    }
}

/// Desktop `isCheckableImage`: only these pictures are ever classified (never videos or other files).
#[uniffi::export]
pub fn explicit_is_checkable_mime(mime: String) -> bool { x::is_checkable_mime(&mime) }

/// Desktop `blockedUploadMessage`.
#[uniffi::export]
pub fn explicit_blocked_message(names: Vec<String>) -> String { x::copy::blocked_upload(&names) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_reads_the_label_only_and_never_loads_the_model() {
        let before = explicit_model_load_count();
        let d = explicit_default_settings();
        assert_eq!(d, ExplicitSettingsFfi { mode: ExplicitModeFfi::Everywhere, level: ExplicitLevelFfi::Strict, action: ExplicitActionFfi::Blur });
        assert_eq!(explicit_view(r#"{"type":"attachment","explicit":"suggestive"}"#.into(), d, false, None), ExplicitViewFfi::Blur);
        assert_eq!(explicit_view(r#"{"type":"attachment"}"#.into(), d, true, Some(ExplicitServerActionFfi::Block)), ExplicitViewFfi::Show);
        assert_eq!(explicit_view(r#"{"type":"klipy_gif","explicit":"explicit"}"#.into(), d, true, Some(ExplicitServerActionFfi::Block)), ExplicitViewFfi::Block);
        let std = ExplicitSettingsFfi { level: ExplicitLevelFfi::Standard, ..d };
        assert_eq!(explicit_view(r#"{"type":"attachment","explicit":"suggestive"}"#.into(), std, false, None), ExplicitViewFfi::Show);
        assert_eq!(explicit_label_of(r#"{"explicit":"explicit"}"#.into()).as_deref(), Some("explicit"));
        assert_eq!(explicit_model_load_count(), before);
    }

    #[test]
    fn copy_round_trips() {
        let c = explicit_copy();
        assert_eq!(c.blocked_label, "Explicit image hidden");
        assert_eq!(c.unavailable_event, "explicit:unavailable");
        assert_eq!(explicit_blocked_message(vec!["a.png".into()]), "\"a.png\" can't be sent here: this server doesn't allow explicit images. Your message is still here.");
    }
}
