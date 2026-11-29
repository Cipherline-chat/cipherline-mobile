//! FFI for bulk emoji upload (server + My Emojis). Logic lives in `cl_sync::emoji_bulk`.
use cl_sync::emoji_bulk as eb;

#[derive(uniffi::Record)]
pub struct BulkEmojiPlanFfi {
    pub accept: u32,
    pub dropped: u32,
    pub message: Option<String>,
}

/// A valid, unused name for a picked file (`taken` = existing names plus earlier picks of this batch).
#[uniffi::export]
pub fn bulk_emoji_name(file_name: String, taken: Vec<String>) -> String { eb::unique_name(&file_name, &taken) }

#[uniffi::export]
pub fn bulk_emoji_plan(picked: u32, remaining: u32, server: bool) -> BulkEmojiPlanFfi {
    let p = eb::plan_batch(picked, remaining, server);
    BulkEmojiPlanFfi { accept: p.accept, dropped: p.dropped, message: p.message }
}

/// `rate_limited` (wait and retry this item) · `server_full` (stop the batch) · `item` (record it, carry on).
#[uniffi::export]
pub fn bulk_emoji_failure_kind(message: String) -> String {
    match eb::classify_failure(&message) { eb::FailureKind::RateLimited => "rate_limited", eb::FailureKind::ServerFull => "server_full", eb::FailureKind::Item => "item" }.into()
}

/// Milliseconds to wait before retry `attempt` (0-based) of a throttled item; `None` = give up on it.
#[uniffi::export]
pub fn bulk_emoji_retry_delay_ms(attempt: u32) -> Option<u64> { eb::retry_delay_ms(attempt) }
