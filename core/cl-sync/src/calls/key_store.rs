//! The DM / group call media-key store — a port of desktop `utils/callKeyStore.ts` (F11 / R-06).
//!
//! A call's E2EE media key arrives in a `call_key` message: from the call's initiator at the
//! start, from ANY participant holding it when a joiner asks (`call_key_request`), and again at a
//! higher `epoch` each time the key rotates. Rules, per (conversation, call):
//!
//! - keyed by the conversation the envelope was routed in, so a key sent in conversation A can
//!   never be the key for a call in conversation B;
//! - NO key held yet (or only the unowned epoch-0 adoption): accept from ANY sender that passed
//!   the sender-trust gate and is not a known non-member;
//! - same epoch + same key → `Duplicate`; same epoch + DIFFERENT key → refused (first writer
//!   wins); an older epoch → refused;
//! - a strictly higher epoch replaces the key when it comes from ANY member (rotation continues
//!   after the initiator left);
//! - a sender known NOT to be a member is refused.
//!
//! Keys this device generated itself (it started the call, rotated it, or minted one while alone)
//! are recorded with [`CallKeyStore::record_local`] — the starting device never receives its own
//! `call_key`, because the device list excludes the sender's own device.
//!
//! Sender IDENTITY (is this envelope really from that device?) is decided before this, by the
//! pipeline's authorship check (`Verdict::Verified`, the fail-closed `key_material` gate).
use std::collections::HashMap;

/// A key lives this long before the rotator replaces it.
pub const CALL_KEY_ROTATION_MS: i64 = 10 * 60_000;
/// Absolute ceiling for any recorded epoch.
pub const CALL_KEY_MAX_EPOCH: i64 = 100_000;
/// The highest epoch accepted as the FIRST key a device holds (a late joiner into a long call).
pub const CALL_KEY_FIRST_EPOCH_MAX: i64 = 1_000;
/// One-off slack above the anchor epoch once a key is held.
pub const CALL_KEY_EPOCH_SLACK: i64 = 64;
/// One epoch of growth is allowed per this much wall time (4x the real rotation rate).
pub const CALL_KEY_EPOCH_STEP_MS: i64 = CALL_KEY_ROTATION_MS / 4;
/// `rotates_at` is believed only within `[now, now + rotation + this]`.
pub const CALL_KEY_ROTATES_AT_MARGIN_MS: i64 = 2 * 60_000;
/// The `key_id` the initiator's first broadcast carries.
pub const CALL_KEY_ID_INITIAL: &str = "initial";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallKeyEntry {
    pub key_b64: String,
    /// 0 = an unowned local adoption; accepted keys are >= 1.
    pub epoch: i64,
    /// Who supplied it. Empty = an unowned local adoption. Informational: grants no authority.
    pub sender_user_id: String,
    /// When this epoch's key is due to be replaced (ms epoch), or None if unknown.
    pub rotates_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKeyDecision {
    Stored,
    Duplicate,
    RefusedInvalid,
    RefusedMember,
    RefusedEpoch,
    RefusedHeld,
}

/// The epoch a rotator would write next, or None when it would exceed the ceiling (stop rotating).
pub fn next_rotation_epoch(held_epoch: i64) -> Option<i64> {
    let next = held_epoch.checked_add(1)?;
    (next <= CALL_KEY_MAX_EPOCH).then_some(next)
}

/// 32-byte AES key, standard base64 (padding optional) — desktop's `/^[A-Za-z0-9+/]{43}=?$/`.
pub fn is_key32_b64(s: &str) -> bool {
    let body = s.strip_suffix('=').unwrap_or(s);
    body.len() == 43 && body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

/// A `rotates_at` we will believe: a parseable time within `[now, now + rotation + skew margin]`.
fn parse_rotates_at(v: Option<&str>, now_ms: i64) -> Option<i64> {
    let t = cl_crypto::time::parse_iso_ms(v?)?;
    Some(t.min(now_ms + CALL_KEY_ROTATION_MS + CALL_KEY_ROTATES_AT_MARGIN_MS).max(now_ms))
}

type Slot = (String, String);

fn slot(conversation_id: &str, call_id: &str) -> Slot {
    (conversation_id.to_owned(), call_id.to_owned())
}

#[derive(Default)]
pub struct CallKeyStore {
    entries: HashMap<Slot, CallKeyEntry>,
    /// Highest epoch seen in ANY well-formed key for the call, accepted or not.
    seen_epoch: HashMap<Slot, i64>,
    /// Who started the call, when we learned it from an `initial` broadcast.
    initiators: HashMap<Slot, String>,
    /// Epoch budget anchor per call: (base epoch, since ms).
    anchors: HashMap<Slot, (i64, i64)>,
}

pub struct RemoteKey<'a> {
    pub conversation_id: &'a str,
    pub call_id: &'a str,
    pub key_b64: &'a str,
    /// `None` = absent (treated as 1, like desktop).
    pub epoch: Option<i64>,
    pub sender_user_id: &'a str,
    /// `Some(false)` = known non-member, `Some(true)` = known member, `None` = unknown.
    pub sender_is_member: Option<bool>,
    pub key_id: Option<&'a str>,
    pub rotates_at: Option<&'a str>,
    pub now_ms: i64,
}

impl CallKeyStore {
    fn epoch_ceiling(&self, k: &Slot, now_ms: i64) -> i64 {
        match self.anchors.get(k) {
            None => CALL_KEY_FIRST_EPOCH_MAX,
            Some(&(base, since)) => {
                let grown = base + CALL_KEY_EPOCH_SLACK + (now_ms - since).max(0) / CALL_KEY_EPOCH_STEP_MS;
                grown.min(CALL_KEY_MAX_EPOCH)
            }
        }
    }

    /// A key received in a `call_key` message, after the sender-trust gate.
    pub fn record_remote(&mut self, i: RemoteKey<'_>) -> CallKeyDecision {
        use CallKeyDecision::*;
        if i.conversation_id.is_empty() || i.call_id.is_empty() || i.sender_user_id.is_empty() || !is_key32_b64(i.key_b64) {
            return RefusedInvalid;
        }
        let epoch = i.epoch.unwrap_or(1);
        if epoch < 1 {
            return RefusedInvalid;
        }
        if i.sender_is_member == Some(false) {
            return RefusedMember;
        }
        let k = slot(i.conversation_id, i.call_id);
        // Peer-claimed epochs are bounded BEFORE they are remembered anywhere.
        if epoch > self.epoch_ceiling(&k, i.now_ms) {
            return RefusedEpoch;
        }
        if epoch > self.seen_epoch.get(&k).copied().unwrap_or(0) {
            self.seen_epoch.insert(k.clone(), epoch);
        }
        let rotates_at_ms = parse_rotates_at(i.rotates_at, i.now_ms).unwrap_or(i.now_ms + CALL_KEY_ROTATION_MS);
        let learn_initiator = |s: &mut Self| {
            // The initiator is whoever sent the call's first broadcast; learned once.
            if i.key_id == Some(CALL_KEY_ID_INITIAL) && epoch == 1 && !s.initiators.contains_key(&k) {
                s.initiators.insert(k.clone(), i.sender_user_id.to_owned());
            }
        };
        let entry = CallKeyEntry { key_b64: i.key_b64.to_owned(), epoch, sender_user_id: i.sender_user_id.to_owned(), rotates_at_ms: Some(rotates_at_ms) };
        match self.entries.get(&k).cloned() {
            // Nothing yet, or only an unowned local adoption (epoch 0): accept from any trusted member.
            existing if existing.as_ref().is_none_or(|e| e.epoch < 1) => {
                let same = existing.as_ref().is_some_and(|e| e.key_b64 == i.key_b64);
                self.anchors.entry(k.clone()).or_insert((epoch, i.now_ms));
                self.entries.insert(k.clone(), entry);
                learn_initiator(self);
                if same { Duplicate } else { Stored }
            }
            Some(e) if epoch < e.epoch => RefusedEpoch,
            Some(e) if epoch == e.epoch => {
                if e.key_b64 != i.key_b64 {
                    return RefusedEpoch;
                }
                learn_initiator(self);
                Duplicate
            }
            // Strictly higher: any member may advance the key.
            _ => {
                self.entries.insert(k.clone(), entry);
                learn_initiator(self);
                Stored
            }
        }
    }

    /// A key known locally. `generated`: this device created it (started the call, rotated it, or
    /// minted one while alone): recorded at `epoch` (else one past the held key, else 1) and
    /// replaces a held key only if strictly higher. Otherwise it is ADOPTED: kept only if nothing
    /// is recorded yet, unowned at epoch 0, so the first accepted key from a member replaces it.
    pub fn record_local(&mut self, conversation_id: &str, call_id: &str, key_b64: &str, self_user_id: &str, generated: bool, epoch: Option<i64>, now_ms: i64) -> CallKeyDecision {
        use CallKeyDecision::*;
        if conversation_id.is_empty() || call_id.is_empty() || key_b64.is_empty() || self_user_id.is_empty() {
            return RefusedInvalid;
        }
        if epoch.is_some_and(|e| !(1..=CALL_KEY_MAX_EPOCH).contains(&e)) {
            return RefusedInvalid;
        }
        let k = slot(conversation_id, call_id);
        let existing = self.entries.get(&k).cloned();
        if existing.as_ref().is_some_and(|e| e.key_b64 == key_b64) {
            return Duplicate;
        }
        if !generated {
            if existing.is_some() {
                return RefusedHeld;
            }
            self.entries.insert(k, CallKeyEntry { key_b64: key_b64.to_owned(), epoch: 0, sender_user_id: String::new(), rotates_at_ms: None });
            return Stored;
        }
        let next = epoch.unwrap_or_else(|| existing.as_ref().map_or(1, |e| e.epoch + 1));
        if existing.as_ref().is_some_and(|e| next <= e.epoch) {
            return RefusedEpoch;
        }
        if next > CALL_KEY_MAX_EPOCH {
            return RefusedInvalid;
        }
        // Epochs this device generated itself are legitimate progress: credit them to the budget.
        match self.anchors.get_mut(&k) {
            Some(a) => a.0 += next - existing.as_ref().filter(|e| e.epoch >= 1).map_or(next, |e| e.epoch),
            None => {
                self.anchors.insert(k.clone(), (next, now_ms));
            }
        }
        if next > self.seen_epoch.get(&k).copied().unwrap_or(0) {
            self.seen_epoch.insert(k.clone(), next);
        }
        // The first key a device generates for a call it did not hear about is the call's own
        // start: this user is the initiator.
        if existing.is_none() && next == 1 && !self.initiators.contains_key(&k) {
            self.initiators.insert(k.clone(), self_user_id.to_owned());
        }
        self.entries.insert(k, CallKeyEntry { key_b64: key_b64.to_owned(), epoch: next, sender_user_id: self_user_id.to_owned(), rotates_at_ms: Some(now_ms + CALL_KEY_ROTATION_MS) });
        Stored
    }

    /// The current key for a call, if any. Without a conversation id the call id must be
    /// unambiguous across conversations, else nothing is returned.
    pub fn get(&self, conversation_id: Option<&str>, call_id: &str) -> Option<&CallKeyEntry> {
        if call_id.is_empty() {
            return None;
        }
        if let Some(c) = conversation_id.filter(|c| !c.is_empty()) {
            return self.entries.get(&slot(c, call_id));
        }
        let mut found: Option<&CallKeyEntry> = None;
        for ((_, cid), e) in &self.entries {
            if cid != call_id {
                continue;
            }
            if found.is_some_and(|f| f.key_b64 != e.key_b64) {
                return None;
            }
            found = Some(e);
        }
        found
    }

    /// The held key as something a member may be handed: only an ACCEPTED key (epoch >= 1). An
    /// epoch-0 adoption is this device's unconfirmed copy — not something to vouch for to others.
    pub fn accepted(&self, conversation_id: &str, call_id: &str) -> Option<CallKeyEntry> {
        self.entries.get(&slot(conversation_id, call_id)).filter(|e| e.epoch >= 1).cloned()
    }

    /// The user who started the call, if this device learned it.
    pub fn initiator_of(&self, conversation_id: &str, call_id: &str) -> Option<&str> {
        self.initiators.get(&slot(conversation_id, call_id)).map(String::as_str)
    }

    /// The highest epoch seen for the call in any well-formed key (0 = none).
    pub fn highest_epoch(&self, conversation_id: &str, call_id: &str) -> i64 {
        let k = slot(conversation_id, call_id);
        self.seen_epoch.get(&k).copied().unwrap_or(0).max(self.entries.get(&k).map_or(0, |e| e.epoch))
    }

    /// Forget everything about a call (it ended).
    pub fn forget(&mut self, call_id: &str) {
        self.entries.retain(|(_, c), _| c != call_id);
        self.seen_epoch.retain(|(_, c), _| c != call_id);
        self.initiators.retain(|(_, c), _| c != call_id);
        self.anchors.retain(|(_, c), _| c != call_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CallKeyDecision::*;

    const K1: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    const K2: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=";
    const K3: &str = "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=";
    const NOW: i64 = 1_700_000_000_000;

    fn rk<'a>(conv: &'a str, call: &'a str, key: &'a str, epoch: Option<i64>, sender: &'a str) -> RemoteKey<'a> {
        RemoteKey { conversation_id: conv, call_id: call, key_b64: key, epoch, sender_user_id: sender, sender_is_member: None, key_id: None, rotates_at: None, now_ms: NOW }
    }

    #[test]
    fn key_in_another_conversation_never_becomes_this_calls_key() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.record_remote(rk("convA", "call1", K1, Some(1), "alice")), Stored);
        assert!(s.get(Some("convB"), "call1").is_none());
        assert_eq!(s.get(Some("convA"), "call1").unwrap().key_b64, K1);
    }

    #[test]
    fn same_epoch_different_key_is_refused_first_writer_wins() {
        let mut s = CallKeyStore::default();
        s.record_remote(rk("c", "k", K1, Some(1), "alice"));
        assert_eq!(s.record_remote(rk("c", "k", K2, Some(1), "bob")), RefusedEpoch);
        assert_eq!(s.get(Some("c"), "k").unwrap().key_b64, K1);
    }

    #[test]
    fn older_epoch_is_refused_from_anyone() {
        let mut s = CallKeyStore::default();
        s.record_remote(rk("c", "k", K1, Some(1), "alice"));
        s.record_remote(rk("c", "k", K2, Some(2), "alice"));
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(1), "alice")), RefusedEpoch);
        assert_eq!(s.record_remote(rk("c", "k", K3, Some(1), "bob")), RefusedEpoch);
        assert_eq!(s.get(Some("c"), "k").unwrap().epoch, 2);
    }

    #[test]
    fn known_non_member_and_malformed_are_refused() {
        let mut s = CallKeyStore::default();
        let mut x = rk("c", "k", K1, Some(1), "mallory");
        x.sender_is_member = Some(false);
        assert_eq!(s.record_remote(x), RefusedMember);
        assert_eq!(s.record_remote(rk("c", "k", "short", Some(1), "alice")), RefusedInvalid);
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(0), "alice")), RefusedInvalid);
        assert_eq!(s.record_remote(rk("", "k", K1, Some(1), "alice")), RefusedInvalid);
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(1), "")), RefusedInvalid);
        assert!(s.get(Some("c"), "k").is_none());
    }

    #[test]
    fn non_member_cannot_advance_a_call_in_progress() {
        let mut s = CallKeyStore::default();
        s.record_remote(rk("c", "k", K1, Some(1), "alice"));
        let mut x = rk("c", "k", K2, Some(2), "mallory");
        x.sender_is_member = Some(false);
        assert_eq!(s.record_remote(x), RefusedMember);
        assert_eq!(s.get(Some("c"), "k").unwrap().epoch, 1);
    }

    #[test]
    fn refused_key_does_not_become_highest_epoch_seen() {
        let mut s = CallKeyStore::default();
        let mut x = rk("c", "k", K1, Some(7), "mallory");
        x.sender_is_member = Some(false);
        s.record_remote(x);
        assert_eq!(s.highest_epoch("c", "k"), 0);
    }

    #[test]
    fn local_adoption_never_displaces_a_held_key() {
        let mut s = CallKeyStore::default();
        s.record_remote(rk("c", "k", K1, Some(1), "alice"));
        assert_eq!(s.record_local("c", "k", K2, "me", false, None, NOW), RefusedHeld);
        assert_eq!(s.get(Some("c"), "k").unwrap().key_b64, K1);
    }

    #[test]
    fn generated_key_must_beat_the_held_epoch() {
        let mut s = CallKeyStore::default();
        s.record_remote(rk("c", "k", K1, Some(3), "alice"));
        assert_eq!(s.record_local("c", "k", K2, "me", true, Some(3), NOW), RefusedEpoch);
        assert_eq!(s.record_local("c", "k", K2, "me", true, Some(2), NOW), RefusedEpoch);
        assert_eq!(s.record_local("c", "k", K2, "me", true, Some(4), NOW), Stored);
        assert_eq!(s.get(Some("c"), "k").unwrap().epoch, 4);
    }

    #[test]
    fn first_key_is_accepted_from_any_trusted_member() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(2), "carol")), Stored);
        assert_eq!(s.accepted("c", "k").unwrap().sender_user_id, "carol");
    }

    #[test]
    fn second_holder_answering_is_a_duplicate_not_a_conflict() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(2), "carol")), Stored);
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(2), "dave")), Duplicate);
    }

    #[test]
    fn higher_epoch_is_accepted_from_any_member() {
        let mut s = CallKeyStore::default();
        let mut a = rk("c", "k", K1, Some(1), "alice");
        a.key_id = Some("initial");
        s.record_remote(a);
        assert_eq!(s.record_remote(rk("c", "k", K2, Some(2), "bob")), Stored);
        assert_eq!(s.get(Some("c"), "k").unwrap().key_b64, K2);
    }

    #[test]
    fn epoch_0_adoption_is_replaced_by_first_accepted_key_from_anyone() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.record_local("c", "k", K1, "me", false, None, NOW), Stored);
        assert!(s.accepted("c", "k").is_none(), "an adoption is not vouched for");
        assert_eq!(s.get(Some("c"), "k").unwrap().epoch, 0);
        assert_eq!(s.record_remote(rk("c", "k", K2, Some(1), "bob")), Stored);
        assert_eq!(s.accepted("c", "k").unwrap().key_b64, K2);
        // The same key arriving for an adopted key is a duplicate.
        let mut s = CallKeyStore::default();
        s.record_local("c", "k", K1, "me", false, None, NOW);
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(1), "bob")), Duplicate);
        assert_eq!(s.accepted("c", "k").unwrap().epoch, 1);
    }

    #[test]
    fn generated_key_without_epoch_is_one_past_held() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.record_local("c", "k", K1, "me", true, None, NOW), Stored);
        assert_eq!(s.get(Some("c"), "k").unwrap().epoch, 1);
        assert_eq!(s.record_local("c", "k", K2, "me", true, None, NOW), Stored);
        assert_eq!(s.get(Some("c"), "k").unwrap().epoch, 2);
    }

    #[test]
    fn the_starting_device_records_its_own_key_and_is_the_initiator() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.record_local("c", "k", K1, "me", true, Some(1), NOW), Stored);
        assert_eq!(s.initiator_of("c", "k"), Some("me"));
        assert_eq!(s.accepted("c", "k").unwrap().sender_user_id, "me");
        // Idempotent.
        assert_eq!(s.record_local("c", "k", K1, "me", true, Some(1), NOW), Duplicate);
    }

    #[test]
    fn initiator_is_the_sender_of_the_epoch_1_initial_broadcast_learned_once() {
        let mut s = CallKeyStore::default();
        let mut a = rk("c", "k", K1, Some(1), "alice");
        a.key_id = Some("initial");
        s.record_remote(a);
        let mut b = rk("c", "k", K1, Some(1), "bob");
        b.key_id = Some("initial");
        s.record_remote(b);
        assert_eq!(s.initiator_of("c", "k"), Some("alice"));
        // A key handed over by a holder names nobody.
        let mut s = CallKeyStore::default();
        let mut sh = rk("c", "k", K1, Some(1), "bob");
        sh.key_id = Some("share");
        s.record_remote(sh);
        assert_eq!(s.initiator_of("c", "k"), None);
        // A refused `initial` does not name the initiator.
        let mut s = CallKeyStore::default();
        let mut x = rk("c", "k", K1, Some(1), "mallory");
        x.key_id = Some("initial");
        x.sender_is_member = Some(false);
        s.record_remote(x);
        assert_eq!(s.initiator_of("c", "k"), None);
    }

    #[test]
    fn highest_epoch_covers_held_and_seen() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.highest_epoch("c", "k"), 0);
        s.record_remote(rk("c", "k", K1, Some(5), "alice"));
        assert_eq!(s.highest_epoch("c", "k"), 5);
        s.record_remote(rk("c", "k", K2, Some(2), "alice")); // refused, lower
        assert_eq!(s.highest_epoch("c", "k"), 5);
    }

    #[test]
    fn rotates_at_is_clamped_and_junk_falls_back_to_ten_minutes() {
        let mut s = CallKeyStore::default();
        let mut far = rk("c", "k1", K1, Some(1), "a");
        let far_iso = cl_crypto::time::to_iso(NOW + 86_400_000);
        far.rotates_at = Some(&far_iso);
        s.record_remote(far);
        assert_eq!(s.accepted("c", "k1").unwrap().rotates_at_ms, Some(NOW + CALL_KEY_ROTATION_MS + CALL_KEY_ROTATES_AT_MARGIN_MS));
        let mut past = rk("c", "k2", K1, Some(1), "a");
        let past_iso = cl_crypto::time::to_iso(NOW - 5_000);
        past.rotates_at = Some(&past_iso);
        s.record_remote(past);
        assert_eq!(s.accepted("c", "k2").unwrap().rotates_at_ms, Some(NOW));
        let mut junk = rk("c", "k3", K1, Some(1), "a");
        junk.rotates_at = Some("not a date");
        s.record_remote(junk);
        assert_eq!(s.accepted("c", "k3").unwrap().rotates_at_ms, Some(NOW + CALL_KEY_ROTATION_MS));
    }

    #[test]
    fn peer_epochs_are_bounded() {
        let mut s = CallKeyStore::default();
        // First key far above the first-epoch cap.
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(CALL_KEY_FIRST_EPOCH_MAX + 1), "a")), RefusedEpoch);
        assert_eq!(s.highest_epoch("c", "k"), 0, "an out-of-budget epoch is not remembered");
        assert_eq!(s.record_remote(rk("c", "k", K1, Some(1), "a")), Stored);
        // Once held, an epoch past anchor + slack is refused at the same instant.
        assert_eq!(s.record_remote(rk("c", "k", K2, Some(1 + CALL_KEY_EPOCH_SLACK + 1), "a")), RefusedEpoch);
        assert_eq!(s.record_remote(rk("c", "k", K2, Some(1 + CALL_KEY_EPOCH_SLACK), "a")), Stored);
    }

    #[test]
    fn rotation_stops_at_the_ceiling() {
        assert_eq!(next_rotation_epoch(1), Some(2));
        assert_eq!(next_rotation_epoch(CALL_KEY_MAX_EPOCH), None);
    }

    #[test]
    fn missing_epoch_is_epoch_1() {
        let mut s = CallKeyStore::default();
        assert_eq!(s.record_remote(rk("c", "k", K1, None, "a")), Stored);
        assert_eq!(s.get(Some("c"), "k").unwrap().epoch, 1);
    }

    #[test]
    fn lookup_without_conversation_must_be_unambiguous() {
        let mut s = CallKeyStore::default();
        s.record_remote(rk("c1", "k", K1, Some(1), "a"));
        assert_eq!(s.get(None, "k").unwrap().key_b64, K1);
        s.record_remote(rk("c2", "k", K2, Some(1), "a"));
        assert!(s.get(None, "k").is_none());
    }

    #[test]
    fn forget_drops_everything_about_a_call() {
        let mut s = CallKeyStore::default();
        s.record_local("c", "k", K1, "me", true, Some(1), NOW);
        s.forget("k");
        assert!(s.get(Some("c"), "k").is_none());
        assert_eq!(s.highest_epoch("c", "k"), 0);
        assert_eq!(s.initiator_of("c", "k"), None);
    }

    #[test]
    fn key_format_matches_desktop() {
        assert!(is_key32_b64(K1));
        assert!(is_key32_b64(&K1[..43]));
        assert!(!is_key32_b64(&format!("{K1}=")));
        assert!(!is_key32_b64("AAAA"));
    }
}
