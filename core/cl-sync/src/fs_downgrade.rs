//! sec-crypto C-05: forward secrecy erodes to "signed prekey only" when no one-time prekey is available for a recipient device.
//! The wrap is still valid (and desktop does the same), but it must not be INVISIBLE: besides the global counters
//! (`forward_secrecy_counts`) every conversation now records WHEN and HOW OFTEN one of its sends rested on the signed prekey alone,
//! so a client can show "not forward secret" for that chat and the key diagnostics can say how many chats are affected.
//!
//! Content-free by design: the record holds a timestamp and two counters under `fs_spk:<conversation>`, never a user, device or key id,
//! and it stays in this phone's encrypted store (an account switch wipes it with the rest of `meta`).
use cl_net::api::now_ms;
use cl_store::repo;

use crate::engine::Engine;

const PREFIX: &str = "fs_spk:";
/// A conversation counts as "recently downgraded" for this long after its last signed-prekey-only send.
pub const RECENT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// `(last_ms, absent_count, forced_count)`.
fn parse(v: &str) -> (i64, u64, u64) {
    let mut it = v.split(',');
    (it.next().and_then(|x| x.parse().ok()).unwrap_or(0), it.next().and_then(|x| x.parse().ok()).unwrap_or(0), it.next().and_then(|x| x.parse().ok()).unwrap_or(0))
}

/// The next stored value after a send with `absent` devices lacking a prekey and `forced` devices whose offered prekey was unusable.
pub(crate) fn bump(prev: Option<&str>, now: i64, absent: u64, forced: u64) -> Option<String> {
    if absent == 0 && forced == 0 { return None; }
    let (_, a, f) = prev.map(parse).unwrap_or((0, 0, 0));
    Some(format!("{now},{},{}", a.saturating_add(absent), f.saturating_add(forced)))
}

impl Engine {
    /// Record one send's downgrade for a conversation (a no-op for a send that mixed a one-time prekey into every wrap).
    pub(crate) fn note_conversation_downgrade(&self, conversation_id: &str, absent: u64, forced: u64) {
        let key = format!("{PREFIX}{conversation_id}");
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let prev = repo::meta_get(c, &key)?;
            if let Some(next) = bump(prev.as_deref(), now_ms(), absent, forced) { repo::meta_set(c, &key, &next)?; }
            Ok(())
        });
    }

    /// Did a send in this conversation rest on the signed prekey alone within the last [`RECENT_MS`]?
    pub fn conversation_forward_secrecy_degraded(&self, conversation_id: &str) -> bool {
        self.with_read(|s| repo::meta_get(s.conn(), &format!("{PREFIX}{conversation_id}"))).ok().flatten()
            .is_some_and(|v| now_ms() - parse(&v).0 <= RECENT_MS)
    }

    /// How many conversations are currently degraded (for the key diagnostics line).
    pub(crate) fn degraded_conversation_count(&self) -> u64 {
        self.with_read(|s| -> u64 {
            let Ok(mut st) = s.conn().prepare("SELECT value FROM meta WHERE key LIKE 'fs_spk:%'") else { return 0 };
            st.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().filter(|v| now_ms() - parse(v).0 <= RECENT_MS).count() as u64).unwrap_or(0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_send_with_a_prekey_for_every_wrap_records_nothing() {
        assert_eq!(bump(None, 10, 0, 0), None);
    }

    #[test]
    fn counters_accumulate_and_the_timestamp_moves() {
        let a = bump(None, 10, 2, 0).unwrap();
        assert_eq!(a, "10,2,0");
        assert_eq!(bump(Some(&a), 20, 1, 1).unwrap(), "20,3,1");
        assert_eq!(parse("garbage"), (0, 0, 0));
    }

    #[test]
    fn recency_window_and_persistence_per_conversation() {
        let e = crate::identity_watch_test_engine();
        assert!(!e.conversation_forward_secrecy_degraded("c1"));
        e.note_conversation_downgrade("c1", 1, 0);
        assert!(e.conversation_forward_secrecy_degraded("c1"));
        assert!(!e.conversation_forward_secrecy_degraded("c2"), "per conversation");
        assert_eq!(e.degraded_conversation_count(), 1);
        // An old record is not "recent".
        e.with_store(|s| repo::meta_set(s.conn(), "fs_spk:c1", &format!("{},1,0", now_ms() - RECENT_MS - 1))).unwrap();
        assert!(!e.conversation_forward_secrecy_degraded("c1"));
        // The record is content-free: no id other than the conversation key.
        e.note_conversation_downgrade("c3", 0, 0);
        assert!(e.with_store(|s| repo::meta_get(s.conn(), "fs_spk:c3")).unwrap().is_none());
    }
}
