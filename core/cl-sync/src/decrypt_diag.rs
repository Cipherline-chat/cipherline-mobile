//! Why an inbound DM / group envelope became a "couldn't decrypt" row (lane decrypt-gaps).
//!
//! Every failure to open an envelope gets ONE reason code, counted per conversation (persistently, small and bounded) and
//! written to the placeholder row as `detail`, so a report can say which case it is instead of "couldn't decrypt". No
//! content and no key material is involved; the only ids are the conversation id (already the row's key) and counts.
//!
//! | code | meaning |
//! |---|---|
//! | `no_entry` | the envelope has no entry for this device (the sender did not wrap to it) |
//! | `unknown_otp` | the entry names a one-time prekey this device no longer holds (already consumed, retired, or never stored) |
//! | `otp_mismatch` | the entry names a one-time prekey this device DOES hold, but the wrap does not open: the public key the server handed out is not the stored one (or the envelope is forged) |
//! | `otp_reused_in_page` | a second envelope of one pull page named a one-time prekey an earlier one already used (a sender that reused a claimed list) |
//! | `wrap_failed` | a signed-prekey-only entry that no held signed prekey opens |
//! | `no_spk` | this device holds no signed prekey at all |
//! | `content_auth` / `signature` | the key opened but the content or the sender signature did not verify |
//! | `malformed` / `legacy` | not a v:3 envelope |
use std::collections::BTreeMap;

use cl_crypto::envelope::{self, EnvelopeError};
use cl_store::repo;

use crate::engine::Engine;

const COUNTS_KEY: &str = "decrypt_fail_counts";
const ORDER_KEY: &str = "decrypt_fail_order";
/// A conversation id longer than this is not counted (the server controls the field; the importer bounds ids the same way).
const MAX_ID_LEN: usize = 128;
/// Conversations tracked (the least recently added are dropped beyond this).
const MAX_CONVERSATIONS: usize = 200;
/// Set when an envelope proves a published one-time prekey is not the stored one: the next key check republishes.
pub(crate) const REPUBLISH_DUE: &str = "otp_republish_due";

pub(crate) fn classify(err: &EnvelopeError, named_otp: Option<u32>, otp_held: bool, spk_count: usize) -> &'static str {
    match err {
        EnvelopeError::NoRecipientEntry => "no_entry",
        EnvelopeError::Legacy => "legacy",
        EnvelopeError::Malformed(_) => "malformed",
        EnvelopeError::ContentAuthFailed => "content_auth",
        EnvelopeError::SigInvalid => "signature",
        EnvelopeError::WrapNone => "malformed",
        // An honest sender / a healthy pool never produces a low-order ephemeral point: it is garbage, not pool drift.
        EnvelopeError::LowOrderPoint => "malformed",
        EnvelopeError::WrapAuthFailed => {
            if spk_count == 0 { "no_spk" }
            else if named_otp.is_some() && otp_held { "otp_mismatch" }
            else if named_otp.is_some() { "unknown_otp" }
            else { "wrap_failed" }
        }
    }
}

/// An `otp_mismatch` is attacker-forgeable (any sender can name a held id with a bad wrap), so it only ever ASKS for a repair:
/// the sequence is bumped every time (a republish already in flight must not swallow a newer signal), but the republish flag
/// is raised at most once per `REPUBLISH_COOLDOWN_MS` since the last republish landed. Returns whether the flag is now set.
fn note_mismatch(c: &cl_store::rusqlite::Connection, now: i64) -> cl_store::Result<bool> {
    let seq: u64 = repo::meta_get(c, crate::account::MISMATCH_SEQ)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    repo::meta_set(c, crate::account::MISMATCH_SEQ, &seq.wrapping_add(1).to_string())?;
    let last: i64 = repo::meta_get(c, crate::account::OTP_REPUBLISH_LAST_MS)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    if last > 0 && now - last < crate::account::REPUBLISH_COOLDOWN_MS && now >= last { return Ok(false); }
    repo::meta_set(c, REPUBLISH_DUE, "1")?;
    Ok(true)
}

impl Engine {
    /// The code for a failed `open_envelope` of `ciphertext_b64`.
    pub(crate) fn decrypt_failure_code(&self, ciphertext_b64: &str, my_device: &str, err: &EnvelopeError) -> &'static str {
        let named = envelope::peek_otp_id(ciphertext_b64, my_device);
        let (held, spks) = self.with_store(|s| {
            let held = named.is_some_and(|id| repo::prekey(s.conn(), "otp", id).ok().flatten().is_some());
            (held, repo::signed_prekeys(s.conn()).map(|v| v.len()).unwrap_or(0))
        });
        classify(err, named, held, spks)
    }

    /// Count one failure for `conversation_id` and log it. An `otp_mismatch` also asks for a republish of the pool.
    pub(crate) fn note_decrypt_failure(&self, conversation_id: &str, code: &'static str) {
        crate::diagnostics::record_delivery("message_decrypt", &format!("decrypt failure: {code}"));
        if conversation_id.len() > MAX_ID_LEN { return; }
        let mut due = false;
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let mut m: BTreeMap<String, BTreeMap<String, u32>> = repo::meta_get(c, COUNTS_KEY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
            *m.entry(conversation_id.to_owned()).or_default().entry(code.to_owned()).or_default() += 1;
            // Least recently UPDATED goes first when full (the old code dropped the smallest id, which a server inventing
            // high-sorting ids could use to evict real counters).
            let mut order: Vec<String> = repo::meta_get(c, ORDER_KEY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
            order.retain(|k| k != conversation_id && m.contains_key(k));
            order.push(conversation_id.to_owned());
            while m.len() > MAX_CONVERSATIONS {
                let k = if order.is_empty() { m.keys().next().cloned().unwrap() } else { order.remove(0) };
                m.remove(&k);
            }
            repo::meta_set(c, ORDER_KEY, &serde_json::to_string(&order).unwrap_or_default())?;
            repo::meta_set(c, COUNTS_KEY, &serde_json::to_string(&m).unwrap_or_default())?;
            if code == "otp_mismatch" { due = note_mismatch(c, cl_net::api::now_ms())?; }
            Ok(())
        });
        if due { self.spawn_key_check(); }
    }

    /// Forget a conversation's failure counters (it was deleted / left / purged): they would otherwise outlive it.
    pub(crate) fn forget_decrypt_counts(&self, conversation_id: &str) {
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let mut m: BTreeMap<String, BTreeMap<String, u32>> = repo::meta_get(c, COUNTS_KEY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
            if m.remove(conversation_id).is_some() { repo::meta_set(c, COUNTS_KEY, &serde_json::to_string(&m).unwrap_or_default())?; }
            Ok(())
        });
    }

    /// (conversation id, reason code, count) for every conversation that ever failed to open an envelope, most failures first.
    pub fn decrypt_failure_counts(&self) -> Vec<(String, String, u32)> {
        let m: BTreeMap<String, BTreeMap<String, u32>> = self.meta(COUNTS_KEY).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let mut out: Vec<(String, String, u32)> = m.into_iter().flat_map(|(c, codes)| codes.into_iter().map(move |(code, n)| (c.clone(), code, n))).collect();
        out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        out
    }
}

impl Engine {
    /// The state of every key problem this device knows about, one plain line each (counts, ages and opaque ids only; never
    /// content): undecryptable inbound DM/group envelopes by reason, how this device's own sends were protected, and every
    /// channel whose latest epoch (as the server named it) is not held. Shown under Settings > Advanced and attached to a
    /// problem report.
    /// The same lines with every id scrubbed (UUID -> `<id>`, the report path's rule), each capped at 300 chars: what Copy and
    /// a problem report carry. The card itself shows the raw ids.
    pub fn key_diagnostics_scrubbed(&self) -> Vec<String> {
        self.key_diagnostics_lines().into_iter().map(|l| crate::diagnostics::scrub_text(&l).chars().take(300).collect()).collect()
    }

    pub fn key_diagnostics_lines(&self) -> Vec<String> {
        let now = cl_net::api::now_ms();
        let mut out = Vec::new();
        for (conv, code, n) in self.decrypt_failure_counts() {
            out.push(format!("decrypt {conv}: {code} x{n}"));
        }
        let (with_otp, spk_only) = self.forward_secrecy_counts();
        out.push(format!("sends: {with_otp} device wraps with a one-time prekey, {spk_only} signed-prekey only"));
        let degraded = self.degraded_conversation_count();
        if degraded > 0 { out.push(format!("chats with a send that was not forward secret in the last 7 days (no one-time prekey): {degraded}")); }
        let (pool, due, republished) = self.with_store(|s| {
            let c = s.conn();
            (repo::prekey_count(c, "otp").unwrap_or(0), repo::meta_get(c, REPUBLISH_DUE).ok().flatten().as_deref() == Some("1"), repo::meta_get(c, "otp_republish_v1").ok().flatten().is_some())
        });
        out.push(format!("one-time prekeys held: {pool}; republish pending: {due}; republished once: {republished}"));
        {
            let (n, e): (u64, u64) = self.meta("key_serve_totals").ok().flatten().and_then(|v| v.split_once(',').map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0)))).unwrap_or((0, 0));
            let refused: u64 = self.meta("key_serve_refused").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0);
            if n + refused > 0 { out.push(format!("channel keys served to others: {n} requests, {e} epochs; refused: {refused}")); }
        }
        let healed: u64 = self.meta(repo::HEALED_COUNT_KEY).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0);
        if healed > 0 { out.push(format!("placeholders replaced by a real copy from history sync: {healed}")); }
        let targets = { let p = self.pacing(); let g = p.lock().unwrap_or_else(|e| e.into_inner()); g.reask.targets.all() };
        for (channel, server, latest) in targets {
            let held = self.held_epochs(&channel).into_iter().max();
            if held.is_some_and(|h| h >= latest) { continue; }
            let (asked, fails, cooling, last) = {
                let p = self.pacing();
                let g = p.lock().unwrap_or_else(|e| e.into_inner());
                let (f, c) = g.asks.failure_state(&channel, now);
                (g.asks.last_ask_at(&channel), f, c, g.asks.last_failure(&channel))
            };
            out.push(format!(
                "channel {channel} (server {server}): server latest #{latest}, held {}, asked {}, failed installs {fails}{}{}",
                held.map(|h| format!("#{h}")).unwrap_or_else(|| "none".into()),
                asked.map(|t| format!("{} s ago", (now - t).max(0) / 1000)).unwrap_or_else(|| "never".into()),
                if cooling { ", cooling off" } else { "" },
                last.map(|(epoch, why)| format!(", last install: #{epoch} {why}")).unwrap_or_default(),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failure_class_gets_its_own_code() {
        use EnvelopeError::*;
        assert_eq!(classify(&NoRecipientEntry, None, false, 1), "no_entry");
        assert_eq!(classify(&WrapAuthFailed, Some(7), false, 1), "unknown_otp");
        assert_eq!(classify(&WrapAuthFailed, Some(7), true, 1), "otp_mismatch");
        assert_eq!(classify(&WrapAuthFailed, None, false, 2), "wrap_failed");
        assert_eq!(classify(&WrapAuthFailed, None, false, 0), "no_spk");
        assert_eq!(classify(&ContentAuthFailed, None, false, 1), "content_auth");
        assert_eq!(classify(&SigInvalid, None, false, 1), "signature");
        assert_eq!(classify(&Legacy, None, false, 1), "legacy");
        assert_eq!(classify(&Malformed("x".into()), None, false, 1), "malformed");
        // B1: a low-order point is garbage whichever one-time prekey the entry names, never "pool drift".
        assert_eq!(classify(&LowOrderPoint, Some(7), true, 1), "malformed");
        assert_eq!(classify(&LowOrderPoint, None, false, 1), "malformed");
    }
}
