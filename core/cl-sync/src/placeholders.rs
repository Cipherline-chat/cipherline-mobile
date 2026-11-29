//! Wording and run-collapse for placeholder rows (desktop `channelDecryptFailure.ts`
//! `placeholderLabel`, `channelKeyWait.ts` `keyMissingRuns` / `keyMissingRunLabel`, and
//! `dmInbound.ts` `placeholderText`).
use cl_crypto::channel::ChannelError;

/// The reason stored on a channel placeholder row for a decrypt/verify failure.
/// `waiting_key` = a key request can fix it; `key_mismatch` = a key for that epoch is held but
/// is not the one used; `unverified` = the sender's signature could not be checked.
pub fn channel_reason(e: &ChannelError) -> &'static str {
    match e {
        ChannelError::KeyMissing { .. } => "waiting_key",
        ChannelError::SignatureInvalid { .. } => "unverified",
        ChannelError::AuthFailed => "key_mismatch",
        _ => "waiting_key",
    }
}

/// A row whose key this device does not hold: `history_restricted` when the member cannot read
/// message history in the channel (`can_read_history == Some(false)`, i.e. permissions are known
/// and lack READ_MESSAGE_HISTORY) and the row is under an OLDER epoch than the latest known (the
/// server withholds old epochs from them — by design, not a failure); else `waiting_key`
/// (desktop `classifyChannelDecryptFailure`).
pub fn key_missing_reason(can_read_history: Option<bool>, epoch: u32, latest_known: Option<u32>) -> &'static str {
    if can_read_history == Some(false) && latest_known.is_some_and(|l| epoch < l) { "history_restricted" } else { "waiting_key" }
}

/// The words a placeholder row shows. `in_channel`: a server channel's (reasons `waiting_key`,
/// `key_mismatch`, `unverified`, `history_restricted`) vs a DM / group's.
pub fn label(reason: &str, in_channel: bool) -> String {
    if in_channel {
        return match reason {
            "key_mismatch" => "Couldn’t decrypt — sent with a different key for this channel",
            "unverified" => "Couldn’t verify who sent this message",
            "history_restricted" => "Sent with an earlier channel key — you can’t read this channel’s history",
            _ => "Couldn’t decrypt — waiting on this channel’s key",
        }.into();
    }
    match reason {
        "unverified_own_device" => "A message from a device not confirmed as yours wasn’t shown",
        "malformed" | "unprocessable" | "sender_unbound" => "A message couldn’t be shown",
        _ => "A message couldn’t be decrypted on this device",
    }.into()
}

/// `keyMissingRunLabel`.
pub fn key_run_label(count: u32) -> String {
    format!("{count} messages waiting for this channel’s key")
}

/// `keyMissingRuns` over consecutive rows' reasons (empty string = not a placeholder): per row
/// the run length on the run's FIRST row (≥ 2), 0 on the other rows of the run (render
/// nothing), and 1 for a row that is not part of a run.
pub fn key_runs(reasons: &[String]) -> Vec<u32> {
    let waiting = |r: &str| r == "waiting_key";
    let mut out = vec![1u32; reasons.len()];
    let mut i = 0;
    while i < reasons.len() {
        if !waiting(&reasons[i]) { i += 1; continue; }
        let mut j = i + 1;
        while j < reasons.len() && waiting(&reasons[j]) { j += 1; }
        if j - i >= 2 {
            out[i] = (j - i) as u32;
            for o in out.iter_mut().take(j).skip(i + 1) { *o = 0; }
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

    #[test]
    fn runs_collapse_two_or_more() {
        assert_eq!(key_runs(&r(&["", "waiting_key", "waiting_key", "waiting_key", "", "waiting_key"])), vec![1, 3, 0, 0, 1, 1]);
        assert_eq!(key_runs(&r(&["waiting_key", "key_mismatch", "waiting_key"])), vec![1, 1, 1]);
        assert!(key_runs(&[]).is_empty());
    }

    #[test]
    fn channel_labels_match_desktop() {
        assert_eq!(label("waiting_key", true), "Couldn’t decrypt — waiting on this channel’s key");
        assert_eq!(label("key_mismatch", true), "Couldn’t decrypt — sent with a different key for this channel");
        assert_eq!(label("unverified", true), "Couldn’t verify who sent this message");
        assert!(label("history_restricted", true).starts_with("Sent with an earlier channel key"));
        assert_eq!(key_run_label(12), "12 messages waiting for this channel’s key");
    }

    #[test]
    fn dm_labels_match_desktop() {
        assert_eq!(label("undecryptable", false), "A message couldn’t be decrypted on this device");
        assert_eq!(label("unverified_own_device", false), "A message from a device not confirmed as yours wasn’t shown");
        assert_eq!(label("malformed", false), "A message couldn’t be shown");
    }

    #[test]
    fn restricted_only_for_older_epochs_without_history_permission() {
        assert_eq!(key_missing_reason(Some(false), 1, Some(2)), "history_restricted");
        assert_eq!(key_missing_reason(Some(false), 2, Some(2)), "waiting_key"); // the current epoch: a real wait
        assert_eq!(key_missing_reason(Some(true), 1, Some(2)), "waiting_key");
        assert_eq!(key_missing_reason(None, 1, Some(2)), "waiting_key"); // permissions unknown
        assert_eq!(key_missing_reason(Some(false), 1, None), "waiting_key");
    }

    #[test]
    fn error_mapping() {
        assert_eq!(channel_reason(&ChannelError::AuthFailed), "key_mismatch");
        assert_eq!(channel_reason(&ChannelError::SignatureInvalid { channel_id: "c".into(), epoch: 1 }), "unverified");
        assert_eq!(channel_reason(&ChannelError::KeyMissing { channel_id: "c".into(), epoch: 1 }), "waiting_key");
    }
}
