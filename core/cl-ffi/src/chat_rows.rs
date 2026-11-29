//! FFI for the chat-rows / drafts lane (docs/handoff/chat-rows-drafts.md). A separate file so it
//! merges cleanly with the other lanes' additions to `engine.rs`.
use super::ClEngine;

#[uniffi::export]
impl ClEngine {
    /// The unsent draft for a conversation / channel id ("" when none).
    pub fn draft_get(&self, conversation_id: String) -> String {
        self.engine.draft_get(&conversation_id).unwrap_or_default()
    }

    /// Save the draft (blank removes it). Call debounced (desktop: 400 ms) and with "" on send.
    pub fn draft_set(&self, conversation_id: String, text: String) {
        self.engine.draft_set(&conversation_id, &text);
    }

    /// (conversation id, one-line preview) for every live draft, for the "Draft: …" list rows.
    pub fn draft_previews(&self) -> Vec<DraftPreviewFfi> {
        self.engine.draft_previews().into_iter().map(|(conversation_id, text)| DraftPreviewFfi { conversation_id, text }).collect()
    }

    /// `server` | `local` | `none`: how this system row can be deleted (desktop `systemRowDeleteMode`).
    pub fn system_row_delete_mode(&self, message_id: String) -> String {
        self.engine.system_row_delete_mode(&message_id).to_owned()
    }

    /// Delete a system row by its mode (`server`: for everyone, needs MANAGE_MESSAGES; `local`: hide here).
    pub fn delete_system_row(&self, message_id: String) -> Result<(), super::ClError> {
        // Queued sends only flush at once from inside the runtime (see `delete_message`).
        let _g = self.rt.enter();
        Ok(self.engine.delete_system_row(&message_id)?)
    }

    /// "Remove from my view" on a system row (this device only).
    pub fn remove_system_row(&self, message_id: String) -> Result<(), super::ClError> {
        Ok(self.engine.remove_system_row(&message_id)?)
    }
}

#[derive(uniffi::Record)]
pub struct DraftPreviewFfi {
    pub conversation_id: String,
    pub text: String,
}

/// The words a placeholder row shows for its `reason` (desktop `placeholderLabel` / `placeholderText`).
#[uniffi::export]
pub fn placeholder_label(reason: String, in_channel: bool) -> String {
    cl_sync::placeholders::label(&reason, in_channel)
}

/// "N messages waiting for this channel's key".
#[uniffi::export]
pub fn key_run_label(count: u32) -> String {
    cl_sync::placeholders::key_run_label(count)
}

/// Run collapse over consecutive rows' placeholder reasons ("" for a non-placeholder): per row,
/// the run length on the run's first row (≥ 2), 0 on the rest (draw nothing), 1 = not in a run.
#[uniffi::export]
pub fn key_missing_runs(reasons: Vec<String>) -> Vec<u32> {
    cl_sync::placeholders::key_runs(&reasons)
}

#[uniffi::export]
impl ClEngine {
    /// A DM / group's notification level on this device: `all` | `mentions` | `none`.
    pub fn chat_notif_mode(&self, conversation_id: String) -> String {
        self.engine.chat_notif_mode(&conversation_id).as_str().to_owned()
    }

    pub fn set_chat_notif_mode(&self, conversation_id: String, mode: String) -> Result<(), super::ClError> {
        let m = cl_sync::server_ext::NotifMode::parse(&mode).ok_or_else(|| super::ClError::Failed { message: "unknown level".into() })?;
        Ok(self.engine.set_chat_notif_mode(&conversation_id, m)?)
    }
}

/// The invite code when `url` is a Cipherline invite link (opens in-app instead of the browser).
#[uniffi::export]
pub fn invite_code_of(url: String) -> Option<String> {
    cl_sync::embeds::invite_code(&url)
}
