//! sec-crypto C-06: DM / group envelopes name their conversation INSIDE the sealed, signed wrapper (`cv`, see
//! `cl_crypto::envelope::encrypt_for_devices_in`). Compatible by construction: desktop and older phones never read the field;
//! envelopes from them carry none and are accepted unchanged.

/// True when a bound envelope was delivered under a different conversation than the one its sender sealed it for.
pub(crate) fn mismatch(sealed: Option<&str>, delivered: &str) -> bool {
    sealed.is_some_and(|c| c != delivered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cl_crypto::envelope::{decrypt_v3, encrypt_for_devices, encrypt_for_devices_in, RecipientDevice, SenderIdentity};
    use cl_crypto::identity;

    fn setup() -> (ed25519_dalek::SigningKey, String, identity::KeyBundle) {
        let key = cl_crypto::keys::generate_ed25519();
        let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
        let rkey = cl_crypto::keys::generate_ed25519();
        (key, pubk, identity::generate_bundle(&rkey))
    }

    fn open(b: &identity::KeyBundle, env: &str) -> cl_crypto::envelope::Decrypted {
        decrypt_v3(env, "d1", b.signed_prekey.private.as_ref(), |_| None).unwrap()
    }

    #[test]
    fn a_bound_envelope_carries_its_conversation_and_an_unbound_one_carries_none() {
        let (key, pubk, b) = setup();
        let sender = SenderIdentity { signing_key: &key, identity_pub_b64: &pubk, user_id: "u", device_id: Some("sd") };
        let to = [RecipientDevice { device_id: "d1".into(), identity_pub_b64: b.identity_key_pub_b64.clone(), spk_pub_b64: b.signed_prekey.pub_b64.clone(), spk_sig_b64: b.signed_prekey.sig_b64.clone(), otp: None }];
        let bound = encrypt_for_devices_in("{\"type\":\"text\",\"text\":\"hi\"}", &sender, &to, None, Some("conv-A")).unwrap();
        let d = open(&b, &bound.envelope_b64);
        assert_eq!(d.conversation_id.as_deref(), Some("conv-A"));
        assert!(d.content_json.contains("\"hi\""), "content untouched");
        let old = encrypt_for_devices("{\"type\":\"text\",\"text\":\"hi\"}", &sender, &to, None).unwrap();
        assert_eq!(open(&b, &old.envelope_b64).conversation_id, None, "an old sender's envelope has none and is accepted");
    }

    #[test]
    fn the_rule_rejects_only_a_bound_envelope_under_another_conversation() {
        assert!(mismatch(Some("dm-1"), "group-G"), "the server relabelled an authentic DM into a group: rejected");
        assert!(!mismatch(Some("dm-1"), "dm-1"));
        assert!(!mismatch(None, "group-G"), "unbound (desktop / older phone) is accepted as before");
    }
}
