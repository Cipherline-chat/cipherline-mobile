//! The message engine. Owns the database, the REST client and the gateway, and runs the
//! desktop/mobile protocol between them:
//!
//! - **account**: sign-in (+ 2FA), a fresh device identity, proof-of-possession registration,
//!   key-bundle upload and one-time-prekey top-up;
//! - **pipeline**: poll-then-ACK — `message:new` is only a trigger; pages are pulled,
//!   decrypted, checked for authorship, persisted in ONE transaction, and acknowledged only
//!   after that commit (the server deletes on ACK, so an ACK before commit is data loss);
//! - **send**: every outgoing message goes through the durable outbox first, so a kill or a
//!   dead network never loses it; retries back off 2 s → 5 min;
//! - **engine**: wires the gateway's events to all of the above and reports to the UI.
pub mod explicit;
pub mod delivery_probe;
mod read_queue;
#[cfg(test)]
mod late_notif_tests;
pub mod conn_judge;
pub mod bg_activity;
pub mod review_prompt;
pub mod bg_socket;
pub mod delivery_reconcile;
pub mod wake_pass;
pub mod xproc;
pub(crate) mod store_cell;
#[cfg(test)]
mod xproc_tests;
pub mod account;
pub mod session_reset;
pub mod account_switch;
pub mod signup;
pub mod onboarding;
pub mod a11y;
pub mod actions;
pub mod authorship;
pub mod own_author;
pub mod content;
pub mod reaction_rule;
pub(crate) mod dm_reaction;
#[cfg(test)]
mod dm_reaction_tests;
pub mod engine;
pub mod media;
pub mod media_thumb;
pub mod media_sniff;
pub mod photo_prep;
pub mod share_outbox;
pub mod media_gate;
pub mod pipeline;
pub mod preview;
pub mod invisible;
pub mod reaction_key;
#[cfg(test)]
mod fuzz_props;
pub mod reply;
pub mod text;
pub mod format;
pub mod friends;
pub mod friend_activity;
pub mod servers;
pub mod dev_seed_server;
pub mod dev_seed_media;
pub mod display_name;
pub mod channel_layout;
pub mod role_inheritance;
pub mod role_icon;
pub mod role_gradient;
pub mod collapse_kv;
mod channel_layout_ops;
pub mod channels;
pub mod channel_moderation;
pub mod server_admin;
pub mod server_ext;
pub mod rail;
pub mod server_life;
pub mod server_mod;
pub mod server_storage;
pub mod call_naming;
pub mod server_template;
pub mod key_cooldown;
pub mod key_fallback;
pub mod key_lifecycle;
pub mod key_lookup_cache;
pub mod key_owed;
pub mod key_pacing;
pub mod key_prefetch;
pub mod key_reask;
pub mod key_rotation;
pub mod key_serve;
pub mod override_edit;
pub mod override_guard;
pub mod settings;
pub mod own_me;
pub mod push;
pub mod notif_preview;
pub mod notify_rules;
pub mod timed_mute;
pub mod mute_state;
pub mod storage_stats;
pub mod conv_state;
pub mod device_setup;
pub mod diagnostics;
pub mod beta_diag;
pub mod avatars;
pub mod public_fetch;
pub mod typing;
pub mod annotation;
pub mod drafts;
pub mod placeholders;
pub mod system_rows;
pub mod retention;
pub mod chat_info;
pub mod long_message;
pub mod profile;
pub mod profile_tabs;
pub mod emoji;
pub mod klipy;
pub mod embeds;
pub mod embeds_send;
#[cfg(test)]
mod embeds_send_tests;
pub mod link_embeds;
pub mod embed_copy_read;
pub mod link_providers;
pub mod link_embed_media;
pub mod embed_sizing;
pub mod leave_link;
pub mod embed_media_proxy;
/// App themes (desktop theme/*.ts): built-ins, custom themes, links, library sync — `docs/specs/app-themes.md`.
pub mod app_theme;
pub mod safety;
pub mod identity_watch;
mod new_device_hold;
mod conv_binding;
mod channel_author;
mod fs_downgrade;
#[cfg(test)]
pub(crate) fn identity_watch_test_engine() -> std::sync::Arc<crate::engine::Engine> {
    crate::engine::Engine::open(crate::engine::EngineConfig {
        db_path: None, db_key: [6; 32],
        api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "test".into(), media_dir: None,
    }).unwrap()
}
pub mod own_ledger;
pub mod link;
pub mod near;
pub mod passkeys;
#[cfg(test)]
mod auth_tests;
pub mod recovery;
pub mod device_trust;
pub mod send;
pub mod history_offer;
pub mod history_vault;
pub mod backup;
pub mod own_sync;
pub mod personal_emoji;
pub mod decrypt_diag;
#[cfg(test)]
mod roster_send_tests;
#[cfg(test)]
mod presence_wake_tests;
#[cfg(test)]
mod wake_cost_tests;
#[cfg(test)]
mod pins_tests;
#[cfg(test)]
mod otp_tests;
#[cfg(test)]
mod phone_battery_tests;
#[cfg(test)]
mod join_history_tests;
#[cfg(test)]
mod signin_keys_tests;
pub mod channel_refs;
pub mod server_emoji;
pub mod art_retention;
pub mod art_resolve;
pub mod stickers;
pub mod report_emoji;
#[cfg(test)]
mod stickers_tests;
pub mod emoji_bulk;
pub mod calls;
pub mod entrance_sound;
pub mod rn_import;
pub mod chat_perms;
pub mod card_style;
pub mod contact_trust;
pub mod key_wait;
pub mod key_wait_pane;
pub mod history_cov;
pub mod profile_content;
pub mod composer_fun;
pub mod own_profile;
pub mod public_avatar;
pub mod palette;
pub mod profile_theme;
pub mod tag_field;
pub mod cosmetic_unlock;
pub mod animated_crop;
pub mod screen_lock;
pub mod client_status;
pub mod billing_display;
pub mod store_policy;
pub mod gift;
pub mod achievements;
pub mod channel_flows;
pub mod discord_claims;
/// Share INTO Cipherline (system share sheet): destinations, multi-destination send, the iOS extension's cross-process hold.
pub mod share_into;
#[cfg(test)]
mod share_into_tests;

pub use engine::{Engine, EngineConfig, EngineEvent, SignInStep};
pub use own_sync::OwnSlot;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Net(#[from] cl_net::NetError),
    #[error(transparent)]
    Store(#[from] cl_store::StoreError),
    #[error("{0}")]
    State(String),
    #[error("{0}")]
    Crypto(String),
    /// A DIFFERENT account is signing in on a phone that still holds another account's data.
    /// Nothing was changed; the UI asks, then calls `confirm_account_switch` / `cancel_account_switch`.
    #[error("This phone still holds another account's data. Confirm to remove it and continue.")]
    AccountSwitchRequired,
}

pub type Result<T> = std::result::Result<T, SyncError>;

/// A short excerpt of a possibly 100 000-character text for one-line surfaces (desktop
/// previewSnippet): at most 400 characters.
pub fn long_message_snippet(t: &str) -> String {
    t.chars().take(400).collect()
}
