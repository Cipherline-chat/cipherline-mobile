//! FFI for the conv-state lane (docs/handoff/conv-state.md). Logic lives in `cl_sync::conv_state`.
use super::ClEngine;

#[uniffi::export]
impl ClEngine {
    /// Whether this chat is still on the phone. False once it was left / removed on another device of
    /// the account (the open thread should close).
    pub fn conversation_exists(&self, conversation_id: String) -> bool {
        self.engine.conversation_exists(&conversation_id)
    }
}
