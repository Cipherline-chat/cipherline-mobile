//! sec-crypto C-01 (owner decision 2026-11-27): a DM contact the person VERIFIED gets a hold, not just a warning, when the server's
//! device list presents a device whose identity key is outside the set the person verified.
//!
//! The "verified device set" is `verified_keys:<user>` (sorted identity keys confirmed out of band; written by
//! `verify_typed_code` = every device listed at that moment, and by `mark_device_verified` = that one device). It lives in the
//! account's own encrypted store: it survives a restart, and an account switch wipes it with the rest of `meta`
//! (`account_switch.rs`). Identities are per DEVICE here, so a key is the device: a device that was never part of the verified
//! set is, by construction, one the person never vouched for.
//!
//! Scope, deliberately narrow:
//!  * DM only (`dm_peer`): groups and channels never reach this (owner rule: identity warnings are DM-only).
//!  * Verified contacts only: an unverified contact's new device is unchanged (desktop parity: pinned silently).
//!  * Everything that is sent through `send_trust_hold` is covered, so call keys (`calls/flow.rs`, F-02) follow the same rule.
//!  * Answered keys (`resolved_pubs`: the person dismissed the banner for exactly that key) and verified keys release it.
//!
//! The hold is evaluated from the roster the send already fetched: no extra request, nothing on the main thread.
use std::collections::HashSet;

use cl_net::dto::ConversationDevice;
use cl_store::repo;

use crate::engine::Engine;
use crate::identity_watch::NEW_DEVICE;

/// The first device of `peer` in `roster` that is not covered by `verified` and has not been answered, if any. Pure.
pub(crate) fn first_unvouched<'a>(peer: &str, roster: &'a [ConversationDevice], verified: &[String], answered: &[String]) -> Option<&'a ConversationDevice> {
    if verified.is_empty() { return None; } // an unverified contact is never held
    roster.iter().filter(|d| d.user_id == peer).find(|d| {
        let Some(p) = d.identity_pub_b64.as_deref() else { return false }; // no key = nothing can be wrapped to it anyway
        !verified.iter().any(|v| v == p) && !answered.iter().any(|a| a == p)
    })
}

/// Every device of `peer` in `roster` that is not covered by `verified` and has not been answered. Pure; the same predicate as
/// [`first_unvouched`], for ALL of them (a call key leaves these out instead of aborting).
pub(crate) fn unvouched_ids(peer: &str, roster: &[ConversationDevice], verified: &[String], answered: &[String]) -> Vec<String> {
    if verified.is_empty() { return vec![]; }
    roster.iter().filter(|d| d.user_id == peer).filter(|d| {
        let Some(p) = d.identity_pub_b64.as_deref() else { return false };
        !verified.iter().any(|v| v == p) && !answered.iter().any(|a| a == p)
    }).map(|d| d.device_id.clone()).collect()
}

/// Meta key: the device ids the server listed for a user the last time it listed any (see [`Engine::reconcile_pins`]).
pub(crate) const LISTED: &str = "listed_devices:";

impl Engine {
    /// The device ids the server last listed for this contact, or `None` before the first listing.
    pub(crate) fn listed_devices(&self, user_id: &str) -> Option<Vec<String>> {
        self.with_read(|s| repo::meta_get(s.conn(), &format!("{LISTED}{user_id}"))).ok().flatten().and_then(|j| serde_json::from_str(&j).ok())
    }

    /// Stale-peer-device fix (mirrors desktop `keyVerification.reconcileWithPublished`). Every device a contact ever registered
    /// left a TOFU pin behind and nothing removed it, so a contact whose machines were reinstalled read "Partly verified (1/14)"
    /// with only a handful of devices alive. On each directory listing of a DM peer's devices:
    ///  * the listed ids are remembered (`listed_devices:<user>`); the trust count reads only those;
    ///  * a pin of an UNLISTED device whose key the person never verified is deleted;
    ///  * a pin whose key IS in the verified set is KEPT (counted nowhere, "gone"): a hostile server must not be able to erase a
    ///    verified state by unlisting a device and listing its own. `verified_keys` is never touched here.
    /// It never creates a pin and never marks anything verified. A listing that names NO device of the peer is ignored (an empty
    /// or failed listing is not evidence that every device is gone). Returns how many pins were deleted.
    pub(crate) fn reconcile_pins(&self, peer: &str, roster: &[ConversationDevice]) -> usize {
        let listed: Vec<String> = roster.iter().filter(|d| d.user_id == peer).map(|d| d.device_id.clone()).collect();
        if listed.is_empty() { return 0; }
        let verified = self.verified_set(peer);
        let json = serde_json::to_string(&listed).unwrap_or_default();
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("{LISTED}{peer}"), &json));
        self.with_store(|s| -> cl_store::Result<usize> {
            let rows: Vec<(String, String)> = {
                let mut st = s.conn().prepare("SELECT device_id, identity_b64 FROM identity_pins WHERE user_id = ?1")?;
                let r = st.query_map([peer], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
                r
            };
            let mut n = 0;
            for (device, key) in rows {
                if listed.contains(&device) || verified.contains(&key) { continue; }
                n += s.conn().execute("DELETE FROM identity_pins WHERE user_id = ?1 AND device_id = ?2", [peer, device.as_str()])?;
            }
            Ok(n)
        }).unwrap_or(0)
    }

    /// Call-key variant of the send-time trust check. A call key is NEVER aborted for a new device of a verified contact (that
    /// is exactly what stopped a friend's call when the contact's machines had been re-registered since they were verified):
    /// the devices the person never vouched for are LEFT OUT of a proactive send, and `answering` (the one device that
    /// explicitly asked for the key, already past `decide_key_request_response`) is still addressed, with the banner raised.
    /// A pinned device presenting ANOTHER key is still a hard hold (security-1 F-02: a swapped key must not get the call).
    /// Returns the device ids to leave out, or `Err(reason)` for the hard hold.
    pub(crate) fn call_key_trust(&self, conversation_id: &str, roster: &[ConversationDevice], answering: Option<&str>) -> std::result::Result<HashSet<String>, String> {
        let Some(peer) = self.dm_peer(conversation_id) else { return Ok(HashSet::new()) };
        self.watch_directory(conversation_id, roster, false);
        let verified = self.verified_set(&peer);
        if verified.is_empty() { return Ok(HashSet::new()); }
        let answered = self.resolved_pubs(&peer);
        if self.pinned_key_changed(&peer, roster, &answered) {
            return Err("A verified contact's safety number changed: not sent until you review it.".to_owned());
        }
        let unvouched = unvouched_ids(&peer, roster, &verified, &answered);
        if let Some(first) = roster.iter().find(|d| d.user_id == peer && unvouched.contains(&d.device_id)) {
            if let Some(p) = first.identity_pub_b64.as_deref() { self.raise_session_identity_warning(&peer, NEW_DEVICE, &first.device_id, p); }
            // Content-free diagnostic: a count, no ids.
            self.emit(crate::engine::EngineEvent::Diagnostic(format!("call key: {} unverified device(s) of a verified contact {}", unvouched.len(), if answering.is_some_and(|a| unvouched.iter().any(|u| u == a)) { "(one asked and is answered)" } else { "left out" })));
        }
        Ok(unvouched.into_iter().filter(|u| Some(u.as_str()) != answering).collect())
    }

    /// `Some(reason)` = hold the send. Raises the session warning (directory-sourced, never durable) so the banner shows.
    pub(crate) fn hold_for_unvouched_device(&self, peer: &str, roster: &[ConversationDevice]) -> Option<String> {
        let verified = self.verified_set(peer);
        let answered = self.resolved_pubs(peer);
        let d = first_unvouched(peer, roster, &verified, &answered)?;
        let p = d.identity_pub_b64.as_deref()?;
        self.raise_session_identity_warning(peer, NEW_DEVICE, &d.device_id, p);
        // Content-free diagnostic: no ids.
        self.emit(crate::engine::EngineEvent::Diagnostic("send held: a verified contact lists a device that was not verified".into()));
        Some("A verified contact has a new device: not sent until you review it.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(user: &str, dev: &str, key: Option<&str>) -> ConversationDevice {
        serde_json::from_value(serde_json::json!({ "device_id": dev, "user_id": user, "identity_pub_b64": key, "spk_pub_b64": null, "sig_b64": null, "spk_id": null })).unwrap()
    }
    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| (*x).to_owned()).collect() }

    #[test]
    fn unverified_contact_is_never_held() {
        let r = [d("bob", "b1", Some("K1")), d("bob", "b2", Some("K2"))];
        assert!(first_unvouched("bob", &r, &[], &[]).is_none());
    }

    #[test]
    fn a_device_outside_the_verified_set_is_found_and_covered_ones_are_not() {
        let r = [d("bob", "b1", Some("K1")), d("bob", "b2", Some("K2"))];
        assert_eq!(first_unvouched("bob", &r, &s(&["K1"]), &[]).map(|x| x.device_id.as_str()), Some("b2"));
        assert!(first_unvouched("bob", &r, &s(&["K1", "K2"]), &[]).is_none());
    }

    #[test]
    fn an_answered_key_releases_only_that_key() {
        let r = [d("bob", "b2", Some("K2")), d("bob", "b3", Some("K3"))];
        assert_eq!(first_unvouched("bob", &r, &s(&["K1"]), &s(&["K2"])).map(|x| x.device_id.as_str()), Some("b3"));
    }

    #[test]
    fn other_users_and_keyless_rows_are_ignored() {
        let r = [d("me", "m2", Some("KM")), d("bob", "b9", None), d("bob", "b1", Some("K1"))];
        assert!(first_unvouched("bob", &r, &s(&["K1"]), &[]).is_none());
    }

    // ── persistence: the verified set is the account's own encrypted store ──

    #[test]
    fn the_verified_set_survives_a_restart_and_an_account_switch_wipes_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.db");
        let roster = [d("bob", "b1", Some("K1")), d("bob", "b2", Some("K2"))];
        {
            let e = crate::key_owed::tests::open_at(1, &path);
            e.write_verified_set("bob", s(&["K1"])).unwrap();
            assert!(e.hold_for_unvouched_device("bob", &roster).is_some());
        } // engine dropped: a restart
        let e = crate::key_owed::tests::open_at(1, &path);
        assert_eq!(e.verified_set("bob"), s(&["K1"]), "persisted");
        assert!(e.hold_for_unvouched_device("bob", &roster).is_some(), "the hold still applies after a restart");
        // A different account signing in on this phone wipes the store, verified sets included: nothing carries over.
        e.wipe_local().unwrap();
        assert!(e.verified_set("bob").is_empty());
        assert!(e.hold_for_unvouched_device("bob", &roster).is_none(), "the new account has verified nobody");
    }
}
