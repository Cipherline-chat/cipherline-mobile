//! Phase I: the device identity, prekeys, channel keyrings and session — everything that must
//! carry over for the server-side device registration to keep working. Validated completely
//! BEFORE the single write transaction.
use cl_crypto::encoding::{b64, from_b64_node, from_hex};
use cl_crypto::identity::verify_signed_prekey;
use cl_crypto::keys;
use cl_store::repo::{self, StoredPrekey};
use cl_store::Store;
use x25519_dalek::PublicKey;
use zeroize::Zeroizing;

use super::mmkv::Mmkv;
use super::{now_ms, RnKeys, RnPaths, RnSession, STATE_KEY};

pub(crate) fn keys_instance(user_id: &str) -> String {
    format!("cl-keys-{user_id}")
}

pub(crate) struct Summary {
    pub signed_prekeys: u32,
    pub one_time_prekeys: u32,
    pub channel_keyrings: u32,
    pub warnings: Vec<String>,
}

fn id_of(key: &str, prefix: &str) -> Option<u32> {
    key.strip_prefix(prefix)?.parse().ok()
}

fn priv32(hex_text: &str) -> Option<Zeroizing<[u8; 32]>> {
    let raw = Zeroizing::new(from_hex(hex_text).ok()?);
    Some(Zeroizing::new(<[u8; 32]>::try_from(raw.as_slice()).ok()?))
}

fn x25519_pub_b64(private: &[u8; 32]) -> String {
    let secret = x25519_dalek::StaticSecret::from(*private);
    b64(PublicKey::from(&secret).as_bytes())
}

pub(crate) fn import(store: &mut Store, paths: &RnPaths, keys_: &RnKeys, session: &RnSession) -> Result<Summary, String> {
    let uid = &session.user_id;
    let mm = Mmkv::open(&paths.mmkv_dir, &keys_instance(uid), &keys_.keys_mmkv).map_err(|e| format!("key store unreadable: {e:?}"))?;
    let get = |k: &str| mm.get_string(k);
    let mut warnings = vec![];

    // Identity: the seed must reproduce the stored public key exactly.
    let seed = get("identity_priv").ok_or("no identity key")?;
    let seed = priv32(&seed).ok_or("identity key malformed")?;
    let identity = keys::ed25519_signing_key(&seed[..]).map_err(|_| "identity key malformed".to_owned())?;
    let identity_pub_b64 = b64(identity.verifying_key().as_bytes());
    let stored_pub = get("identity_pub").ok_or("no identity public key")?;
    if from_b64_node(&stored_pub) != identity.verifying_key().as_bytes() {
        return Err("identity key does not match its public key".into());
    }
    let registration_id: u32 = get("registration_id").and_then(|v| v.parse().ok()).ok_or("no registration id")?;
    let device_id = session.device_id.clone().ok_or("no device id (never registered)")?;

    // Signed prekeys: every id held, each public half re-derived, signature checked.
    let mut spks: Vec<StoredPrekey> = vec![];
    let mut spk_ids: Vec<u32> = mm.keys().filter_map(|k| id_of(k, "signed_prekey_priv_")).collect();
    spk_ids.sort_unstable();
    let active: u32 = get("signed_prekey_active_id").and_then(|v| v.parse().ok()).unwrap_or(0);
    for id in &spk_ids {
        let Some(private) = get(&format!("signed_prekey_priv_{id}")).and_then(|h| priv32(&h)) else {
            warnings.push(format!("signed prekey {id}: malformed, skipped"));
            continue;
        };
        let pub_b64 = x25519_pub_b64(&private);
        if let Some(stored) = get(&format!("signed_prekey_pub_{id}")) {
            if from_b64_node(&stored) != from_b64_node(&pub_b64) {
                warnings.push(format!("signed prekey {id}: public half mismatch, skipped"));
                continue;
            }
        }
        let sig = get(&format!("signed_prekey_sig_{id}")).map(|s| s.to_string());
        let sig_ok = sig.as_deref().is_some_and(|s| verify_signed_prekey(&identity_pub_b64, &pub_b64, s));
        let sig = if sig_ok {
            sig
        } else if *id == active || spk_ids.last() == Some(id) {
            // RN re-signs a missing/stale active signature the same way (keys.ts repair path).
            Some(b64(&keys::sign(&identity, &cl_crypto::encoding::from_b64(&pub_b64).map_err(|_| "spk encoding")?)))
        } else {
            warnings.push(format!("signed prekey {id}: bad signature, kept unsigned"));
            None
        };
        spks.push(StoredPrekey { id: *id, private, pub_b64, sig_b64: sig });
    }
    if spks.is_empty() {
        return Err("no usable signed prekey".into());
    }

    // One-time prekeys still held (consumed ones were deleted by RN).
    let mut otps: Vec<StoredPrekey> = vec![];
    for id in mm.keys().filter_map(|k| id_of(k, "otp_priv_")) {
        let Some(private) = get(&format!("otp_priv_{id}")).and_then(|h| priv32(&h)) else { continue };
        let pub_b64 = x25519_pub_b64(&private);
        if let Some(stored) = get(&format!("otp_pub_{id}")) {
            if from_b64_node(&stored) != from_b64_node(&pub_b64) {
                warnings.push(format!("one-time prekey {id}: public half mismatch, skipped"));
                continue;
            }
        }
        otps.push(StoredPrekey { id, private, pub_b64, sig_b64: None });
    }
    otps.sort_by_key(|o| o.id);
    let otp_max: u32 = get("otp_max_id").and_then(|v| v.parse().ok()).unwrap_or(0).max(otps.last().map_or(0, |o| o.id));
    let spk_max = spks.last().map_or(0, |s| s.id);

    // Channel sender keyrings: copied verbatim (same JSON the native keyring reads).
    let rings: Vec<(String, Zeroizing<String>)> =
        mm.keys().filter(|k| k.starts_with("channel_keys:")).filter_map(|k| get(k).map(|v| (k.to_owned(), v))).collect();

    let summary = Summary { signed_prekeys: spks.len() as u32, one_time_prekeys: otps.len() as u32, channel_keyrings: rings.len() as u32, warnings };
    let seed_hex = Zeroizing::new(cl_crypto::encoding::hex(&seed[..]));
    let now = now_ms();
    store
        .tx(|c| {
            for s in &spks {
                repo::put_prekey(c, "spk", s, now)?;
            }
            for o in &otps {
                repo::put_prekey(c, "otp", o, now)?;
            }
            // Ids RN issued must never be reused by a rotation even if their keys are consumed.
            repo::meta_set(c, "prekey_floor:otp", &otp_max.to_string())?;
            repo::meta_set(c, "prekey_floor:spk", &spk_max.to_string())?;
            for (k, v) in &rings {
                repo::meta_set(c, k, v)?;
            }
            repo::meta_set(c, "identity_seed_hex", &seed_hex)?;
            repo::meta_set(c, "registration_id", &registration_id.to_string())?;
            repo::meta_set(c, "device_id", &device_id)?;
            repo::meta_set(c, "access_token", &session.access_token)?;
            repo::meta_set(c, "refresh_token", &session.refresh_token)?;
            // RN already registered this device and uploaded its bundle; maintenance (rotation
            // check) runs on the first start.
            repo::meta_set(c, "bundle_uploaded", "1")?;
            repo::meta_set(c, "keys_checked_ms", "0")?;
            repo::meta_set(c, "user_id", &session.user_id)?;
            repo::meta_set(c, "rn_import_user", &session.user_id)?;
            repo::meta_set(c, STATE_KEY, "identity")
        })
        .map_err(|e| format!("could not write the native database: {e}"))?;
    Ok(summary)
}
