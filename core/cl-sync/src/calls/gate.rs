//! The call key gate — a port of desktop `utils/callKeyGate.ts`.
//!
//! A call room must NEVER be built without its media key. Desktop 1.0.15 mounted DM/group calls
//! in plaintext whenever `call_key` had not arrived yet (the key gate only covered Calls
//! channels); this gate is the fix, and the rule here is the same: until a key is in hand the
//! answer is `Blocked`. There is deliberately NO "connect without encryption" outcome, and no
//! timeout turns `Blocked` into `Connect` — `stalled` only lets the UI say "this is taking
//! longer than usual" and offer a way out.
//!
//! The UI must call [`crate::Engine::call_key_gate`] (DM / group) or
//! [`crate::Engine::voice_key_gate`] (server voice channel) and connect LiveKit ONLY on
//! `Connect`, setting the returned key on the SDK's key provider (HKDF key derivation, salt
//! `LKFrameEncryptionKey`; the raw key bytes are the base64-decoded `key_b64`).

/// How long a join may wait for its key before the UI says it is taking a while.
pub const CALL_KEY_STALL_MS: i64 = 20_000;
/// How long a voice-channel room may keep the last good key while the channel key is unavailable.
pub const CALL_KEY_DEGRADED_GRACE_MS: i64 = 15_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallKeyGate {
    Blocked { stalled: bool },
    Connect { key_b64: String, epoch: i64, degraded: bool },
}

/// The DM / group call gate: connect only with a key the store holds.
pub fn resolve_dm_gate(held: Option<(String, i64)>, waiting_since_ms: Option<i64>, now_ms: i64) -> CallKeyGate {
    match held {
        Some((key_b64, epoch)) if !key_b64.is_empty() => CallKeyGate::Connect { key_b64, epoch, degraded: false },
        _ => CallKeyGate::Blocked { stalled: waiting_since_ms.is_some_and(|w| (now_ms - w).max(0) >= CALL_KEY_STALL_MS) },
    }
}

/// The server voice-channel gate (desktop `resolveCallKeyGate` with a `channelId`).
pub fn resolve_channel_gate(
    ready: Option<(String, i64)>,
    last_good: Option<(String, i64)>,
    waiting_since_ms: Option<i64>,
    now_ms: i64,
) -> CallKeyGate {
    let elapsed = waiting_since_ms.map_or(0, |w| (now_ms - w).max(0));
    if let Some((key_b64, epoch)) = ready {
        return CallKeyGate::Connect { key_b64, epoch, degraded: false };
    }
    if let Some((key_b64, epoch)) = last_good {
        return CallKeyGate::Connect { key_b64, epoch, degraded: elapsed >= CALL_KEY_DEGRADED_GRACE_MS };
    }
    CallKeyGate::Blocked { stalled: elapsed >= CALL_KEY_STALL_MS }
}

/// LiveKit key-ring slot for an epoch (desktop `ringIndexForEpoch`): 1..15; index 0 is the
/// legacy / newest-key slot. A ring-capable client installs every epoch's key at BOTH its ring
/// slot and index 0, and sends at index 0 unless every remote advertises attribute `cl.ekr = "1"`.
pub fn ring_index_for_epoch(epoch: i64) -> u32 {
    (1 + epoch.rem_euclid(15)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_connects_keyless() {
        for waited in [0, 1_000, CALL_KEY_STALL_MS, 10 * CALL_KEY_STALL_MS] {
            assert!(matches!(resolve_dm_gate(None, Some(0), waited), CallKeyGate::Blocked { .. }), "waited {waited}");
        }
        assert!(matches!(resolve_dm_gate(Some((String::new(), 1)), Some(0), 99), CallKeyGate::Blocked { .. }));
    }

    #[test]
    fn stalls_only_flag_never_unblock() {
        assert_eq!(resolve_dm_gate(None, Some(0), CALL_KEY_STALL_MS - 1), CallKeyGate::Blocked { stalled: false });
        assert_eq!(resolve_dm_gate(None, Some(0), CALL_KEY_STALL_MS), CallKeyGate::Blocked { stalled: true });
        assert_eq!(resolve_dm_gate(None, None, 1_000_000), CallKeyGate::Blocked { stalled: false });
    }

    #[test]
    fn connects_with_key() {
        assert_eq!(resolve_dm_gate(Some(("k".into(), 3)), None, 0), CallKeyGate::Connect { key_b64: "k".into(), epoch: 3, degraded: false });
    }

    #[test]
    fn channel_gate_uses_last_good_then_degrades() {
        let g = |ready, last, w, n| resolve_channel_gate(ready, last, w, n);
        assert_eq!(g(None, None, Some(0), CALL_KEY_STALL_MS), CallKeyGate::Blocked { stalled: true });
        assert_eq!(g(None, Some(("old".into(), 1)), Some(0), 1_000), CallKeyGate::Connect { key_b64: "old".into(), epoch: 1, degraded: false });
        assert_eq!(g(None, Some(("old".into(), 1)), Some(0), CALL_KEY_DEGRADED_GRACE_MS), CallKeyGate::Connect { key_b64: "old".into(), epoch: 1, degraded: true });
        assert_eq!(g(Some(("new".into(), 2)), Some(("old".into(), 1)), Some(0), 99_999), CallKeyGate::Connect { key_b64: "new".into(), epoch: 2, degraded: false });
    }

    #[test]
    fn ring_slots_are_1_to_15_and_adjacent_epochs_differ() {
        for e in 1..200i64 {
            let a = ring_index_for_epoch(e);
            assert!((1..=15).contains(&a));
            assert_ne!(a, ring_index_for_epoch(e + 1));
        }
    }
}
