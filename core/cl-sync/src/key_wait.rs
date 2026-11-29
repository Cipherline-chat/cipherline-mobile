//! Channel key-wait state for the composer (desktop `awaitingChannelKeys` -> `keyMissing`,
//! ChatPane `CP:8733`, `CP:8940-9000`).
//!
//! A server channel is end-to-end encrypted under a key only members' devices hold. A device that
//! just joined has none until a holder delivers it; until then it cannot send (the outbox would
//! only retry). The state is "no key at all for this channel AND we are actually waiting for one":
//! marked when history arrives undecryptable for want of a key, or a send finds no key to use,
//! and implied clear the moment any key is installed. Not ported: desktop's separate
//! "couldn't install" cool-off (native has no install-retry give-up path), so the composer only
//! ever shows the plain "Waiting for channel keys" wording.
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::engine::Engine;

fn waiting() -> &'static Mutex<HashSet<String>> {
    static W: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

pub(crate) fn mark_waiting(channel_id: &str) { waiting().lock().unwrap().insert(channel_id.to_owned()); }
pub(crate) fn clear_waiting(channel_id: &str) { waiting().lock().unwrap().remove(channel_id); }
pub(crate) fn is_marked(channel_id: &str) -> bool { waiting().lock().unwrap().contains(channel_id) }

/// Composer placeholder while waiting (desktop copy).
pub const WAITING_PLACEHOLDER: &str = "Waiting for channel keys — they arrive automatically…";
pub const WAITING_TITLE: &str = "Waiting for channel keys";
pub const WAITING_BODY: &str = "This channel is end-to-end encrypted with a key only members' devices hold — the server never sees it. Your device hasn't received it yet, which happens if you're new here, just joined, or were just given access to this channel.";
pub const WAITING_NOTE: &str = "No action needed — another member's device delivers it automatically the moment it's online, and sending unlocks right away.";

/// What the channel composer shows (desktop `ChatPane` `keyMissing` / `canSend`, `ChatPane.tsx:2500-2502`, `2638-2639`, `9157-9164`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerGate {
    /// Typeable (or not a server channel / nothing known to wait for).
    Open,
    /// Greyed, not typeable, with [`WAITING_PLACEHOLDER`]: SEND_MESSAGES held, no key here yet.
    WaitingForKey,
    /// The permission message; wins over the key wait (a read-only member has nothing to encrypt).
    NoPermission,
}

/// The facts the decision reads, all from the same places desktop reads them.
pub struct GateFacts {
    /// A DM or group has no shared channel key to wait for: it is never key-gated.
    pub is_server_channel: bool,
    /// The channel carries sender keys (text / calls kinds); other kinds are never gated.
    pub carries_keys: bool,
    /// `canSend`: SEND_MESSAGES, permissive while the permissions are unknown (desktop `channelPermissions === undefined`).
    pub can_send: bool,
    /// This device holds at least one key of the channel.
    pub key_held: bool,
    /// Desktop's `awaitingChannelKeys[channel]`: set by a key-wait open, a send with no key, a lost mint claim, and the
    /// jittered mint of the open never-keyed channel; only a held key clears it.
    pub marked: bool,
    /// The sweep's `noKeySet`: the server lists a key for the channel (`latest_epoch > 0`) that this device lacks.
    pub server_lists_key: bool,
}

/// Desktop's rule as a pure function. Order matters: permission first (message wins), then a held key always opens
/// (a channel with a key never shows the gate), then any waiting fact.
pub fn composer_gate(f: &GateFacts) -> ComposerGate {
    if !f.is_server_channel { return ComposerGate::Open; }
    if !f.can_send { return ComposerGate::NoPermission; }
    if !f.carries_keys || f.key_held { return ComposerGate::Open; }
    if f.marked || f.server_lists_key { ComposerGate::WaitingForKey } else { ComposerGate::Open }
}

impl Engine {
    /// The channel composer's state for the UI to observe. DMs / groups: always `Open`.
    pub fn channel_composer_gate(&self, channel_id: &str) -> ComposerGate {
        let Some(server_id) = self.server_of_channel(channel_id) else { return ComposerGate::Open };
        let listed = self.server_layout(&server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id));
        let carries_keys = listed.as_ref().map_or(true, |c| crate::key_serve::carries_sender_keys(&c.kind));
        let held = self.keyring(channel_id).latest_epoch(channel_id).is_some();
        if held { clear_waiting(channel_id); }
        composer_gate(&GateFacts {
            is_server_channel: true,
            carries_keys,
            can_send: self.composer_gates(channel_id).can_send,
            key_held: held,
            marked: is_marked(channel_id),
            server_lists_key: listed.as_ref().is_some_and(|c| c.latest_epoch > 0),
        })
    }

    /// True while the composer is greyed for want of a key.
    pub fn channel_key_waiting(&self, channel_id: &str) -> bool { self.channel_composer_gate(channel_id) == ComposerGate::WaitingForKey }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f() -> GateFacts { GateFacts { is_server_channel: true, carries_keys: true, can_send: true, key_held: false, marked: false, server_lists_key: false } }

    #[test]
    fn decision_table_matches_desktop() {
        use ComposerGate::*;
        // DM / group: never gated, whatever else is true.
        assert_eq!(composer_gate(&GateFacts { is_server_channel: false, marked: true, can_send: false, ..f() }), Open);
        // Keyed channel never shows the gate, marked or listed or not.
        assert_eq!(composer_gate(&GateFacts { key_held: true, marked: true, server_lists_key: true, ..f() }), Open);
        // Nothing known to wait for (not listed, not marked): open.
        assert_eq!(composer_gate(&f()), Open);
        // Each waiting fact alone gates a sender: a mark (mint pending / key-wait open / failed send / lost claim)...
        assert_eq!(composer_gate(&GateFacts { marked: true, ..f() }), WaitingForKey);
        // ...and the server listing a key we lack.
        assert_eq!(composer_gate(&GateFacts { server_lists_key: true, ..f() }), WaitingForKey);
        // No SEND_MESSAGES: the permission message, never the key message, with or without a key / wait.
        assert_eq!(composer_gate(&GateFacts { can_send: false, marked: true, server_lists_key: true, ..f() }), NoPermission);
        assert_eq!(composer_gate(&GateFacts { can_send: false, key_held: true, ..f() }), NoPermission);
        // A kind with no sender keys is never key-gated.
        assert_eq!(composer_gate(&GateFacts { carries_keys: false, marked: true, server_lists_key: true, ..f() }), Open);
    }

    #[test]
    fn marks_are_per_channel_and_clearable() {
        mark_waiting("kw-a");
        assert!(is_marked("kw-a") && !is_marked("kw-b"));
        clear_waiting("kw-a");
        assert!(!is_marked("kw-a"));
    }
}
