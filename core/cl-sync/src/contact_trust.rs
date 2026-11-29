//! Contact trust badge (desktop `utils/contactTrust.ts`): the one vocabulary behind a verification
//! icon, here for the incoming-call card (`callerTrust`).
//!
//! Native's verification state is the safety-number flow (`safety.rs`): "I compared this
//! elsewhere" records the contact's whole published key set as verified (`verified_keys:<user>`).
//! The devices this phone knows for a contact are its identity pins. A pinned device counts as
//! verified when its key is in the recorded set. A sender whose key does not match its pin never
//! gets this far (the pipeline drops the envelope), so `compromised` is not derivable here.
//! Not carried over: the legacy (> 1 year) vouch level - native only has v2 codes - and the
//! "active device" refinement, which needs the call envelope's device id.
use crate::engine::Engine;

#[derive(Clone, Debug, PartialEq)]
pub struct ContactTrust {
    /// `verified` | `partially_verified` | `unverified` | `unverifiable`
    pub level: &'static str,
    pub verified_count: u32,
    pub device_count: u32,
}

/// Desktop `deriveContactTrust` over per-device verified flags.
pub fn derive(device_verified: &[bool]) -> ContactTrust {
    let device_count = device_verified.len() as u32;
    let verified_count = device_verified.iter().filter(|v| **v).count() as u32;
    let level = if device_count == 0 { "unverifiable" }
        else if verified_count == device_count { "verified" }
        else if verified_count == 0 { "unverified" }
        else { "partially_verified" };
    ContactTrust { level, verified_count, device_count }
}

/// Desktop `trustLabel`.
pub fn label(t: &ContactTrust) -> String {
    match t.level {
        "verified" => "Verified".into(),
        "partially_verified" => format!("Partly verified ({}/{})", t.verified_count, t.device_count),
        "unverified" => "Not verified".into(),
        _ => "No keys on record".into(),
    }
}

/// Desktop `trustExplanation` (the hover text; shown under the badge on the call card).
pub fn explanation(t: &ContactTrust, name: &str) -> String {
    match t.level {
        "verified" if t.device_count > 1 => format!("You have confirmed all {} of {name}'s devices out of band. Messages and calls with them are end-to-end encrypted to keys you have personally vouched for.", t.device_count),
        "verified" => format!("You have confirmed {name}'s identity out of band. Messages and calls with them are end-to-end encrypted to a key you have personally vouched for."),
        "partially_verified" => {
            let left = t.device_count - t.verified_count;
            format!("You have confirmed {} of {name}'s {} devices. The other {left} {} not verified — and everything you send reaches {} too. Verify the rest for a full green shield.",
                t.verified_count, t.device_count, if left == 1 { "is" } else { "are" }, if left == 1 { "it" } else { "them" })
        }
        "unverified" => format!("You have never confirmed {name}'s identity out of band. The encryption is working, but nothing except the server's word says these keys are really theirs."),
        _ => format!("{name} has no encryption keys on record yet, so there is nothing to verify. Wait until they have connected from a device."),
    }
}

impl Engine {
    /// Desktop `isUserKnown` (M-01): the id resolves to a person this device has a name for (a
    /// friend, a DM / group peer, a server member). Only then is a user mention tappable.
    pub fn user_known(&self, user_id: &str) -> bool {
        !user_id.is_empty() && self.with_read(|s| cl_store::repo::user_name(s.conn(), user_id)).ok().flatten().is_some_and(|n| !n.trim().is_empty())
    }

    /// The trust level of a contact from local state only (pins + the recorded verified set).
    pub fn contact_trust(&self, user_id: &str) -> ContactTrust {
        let verified: Vec<String> = self.with_read(|s| cl_store::repo::meta_get(s.conn(), &format!("verified_keys:{user_id}"))).ok().flatten()
            .and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let pins: Vec<(String, String)> = self.with_read(|s| -> cl_store::Result<Vec<(String, String)>> {
            let mut st = s.conn().prepare("SELECT device_id, identity_b64 FROM identity_pins WHERE user_id = ?1 ORDER BY device_id")?;
            let rows = st.query_map([user_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        }).unwrap_or_default();
        // Only the devices the server still lists count: a pin of a device the contact no longer has (a reinstall mints a new
        // device id) would read "Partly verified (1/14)" for ever. Before the first listing every pin counts, as before.
        let listed = self.listed_devices(user_id);
        derive(&pins.iter().filter(|(d, _)| listed.as_ref().is_none_or(|l| l.contains(d))).map(|(_, p)| verified.contains(p)).collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_match_desktop() {
        assert_eq!(derive(&[]).level, "unverifiable");
        assert_eq!(derive(&[true]).level, "verified");
        assert_eq!(derive(&[false, false]).level, "unverified");
        let p = derive(&[true, false, true]);
        assert_eq!((p.level, p.verified_count, p.device_count), ("partially_verified", 2, 3));
    }

    #[test]
    fn labels_and_copy() {
        assert_eq!(label(&derive(&[true, false])), "Partly verified (1/2)");
        assert_eq!(label(&derive(&[false])), "Not verified");
        assert_eq!(label(&derive(&[])), "No keys on record");
        assert!(explanation(&derive(&[true, false]), "Ann").contains("The other 1 is not verified — and everything you send reaches it too."));
        assert!(explanation(&derive(&[true, true]), "Ann").starts_with("You have confirmed all 2 of Ann's devices"));
    }
}
