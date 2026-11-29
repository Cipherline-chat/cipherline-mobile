//! On-device crypto self-test: the same desktop oracle vectors the unit tests use, compiled into
//! the library, run on the phone's own CPU. A pass means this build, on this device, is
//! byte-compatible with desktop.
use std::time::Instant;

use cl_crypto::blob;
use cl_crypto::encoding::from_b64;
use cl_crypto::envelope::{self, EncryptRandomness, RecipientDevice, SenderIdentity};
use cl_crypto::channel::{self, ChannelArrival, ChannelKeyring};
use cl_crypto::{attestation, backup_container, identity, kdf, keys, pow, verification};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const KDF: &str = include_str!("../../../test-vectors/kdf.json");
const FILE: &str = include_str!("../../../test-vectors/file-crypto.json");
const DM: &str = include_str!("../../../test-vectors/dm-envelope-v3.json");
const CHANNEL: &str = include_str!("../../../test-vectors/channel-binding-v2.json");
const BACKUP: &str = include_str!("../../../test-vectors/backup-container-v3.json");
const SAFETY: &str = include_str!("../../../test-vectors/safety-number.json");
const CONTACT: &str = include_str!("../../../test-vectors/contact-code.json");
const PROOF: &str = include_str!("../../../test-vectors/device-proof.json");
const POW: &str = include_str!("../../../test-vectors/pow.json");
const ATTEST: &str = include_str!("../../../test-vectors/attestation.json");

#[derive(uniffi::Record, Clone, Debug)]
pub struct SelfTestCase {
    pub name: String,
    pub passed: bool,
    pub detail: String,
    pub micros: u64,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct SelfTestReport {
    pub passed: u32,
    pub failed: u32,
    pub cases: Vec<SelfTestCase>,
}

fn s(v: &Value, k: &str) -> Result<String, String> {
    v[k].as_str().map(str::to_owned).ok_or_else(|| format!("missing {k}"))
}

fn h<const N: usize>(x: &str) -> Result<[u8; N], String> {
    hex::decode(x).map_err(|e| e.to_string())?.try_into().map_err(|_| "wrong length".to_owned())
}

fn case(name: &str, f: impl FnOnce() -> Result<String, String>) -> SelfTestCase {
    let t = Instant::now();
    let r = f();
    let micros = t.elapsed().as_micros() as u64;
    match r {
        Ok(detail) => SelfTestCase { name: name.into(), passed: true, detail, micros },
        Err(detail) => SelfTestCase { name: name.into(), passed: false, detail, micros },
    }
}

fn kdf_subkeys() -> Result<String, String> {
    let v: Value = serde_json::from_str(KDF).map_err(|e| e.to_string())?;
    let mut n = 0;
    for c in v["cases"].as_array().ok_or("no cases")? {
        if !s(c, "name")?.starts_with("secure-local-store-subkey") {
            continue;
        }
        let master: [u8; 32] = from_b64(&s(c, "master_key_b64")?).map_err(|e| e.to_string())?.try_into().map_err(|_| "len")?;
        let got = kdf::user_subkey(&master, &s(c, "user_id")?);
        if hex::encode(got.as_ref()) != s(c, "derived_subkey_raw_hex")? {
            return Err(format!("subkey mismatch for {}", s(c, "name")?));
        }
        n += 1;
    }
    Ok(format!("{n} per-account subkeys match desktop"))
}

fn attachment_1mib() -> Result<String, String> {
    let v: Value = serde_json::from_str(FILE).map_err(|e| e.to_string())?;
    let c = &v["cases"]["attachment_1mib"];
    let pt: Vec<u8> = (0..1_048_576usize).map(|i| (i % 256) as u8).collect();
    let key = blob::file_key_from_b64(&s(c, "file_key_b64")?).map_err(|e| e.to_string())?;
    let iv: [u8; 12] = from_b64(&s(&c["chat_attachment_variant"], "iv_b64")?).map_err(|e| e.to_string())?.try_into().map_err(|_| "len")?;
    let t = Instant::now();
    let ct = blob::seal(key.as_ref(), &iv, &pt).map_err(|e| e.to_string())?;
    let enc_us = t.elapsed().as_micros();
    if hex::encode(Sha256::digest(&ct)) != s(&c["chat_attachment_variant"], "encrypted_sha256")? {
        return Err("1 MiB ciphertext differs from desktop".into());
    }
    let t = Instant::now();
    let back = blob::decrypt_blob(key.as_ref(), &iv, &ct).map_err(|e| e.to_string())?;
    let dec_us = t.elapsed().as_micros();
    if back.as_slice() != pt.as_slice() {
        return Err("round trip differs".into());
    }
    Ok(format!("1 MiB AES-256-GCM matches desktop; encrypt {enc_us} µs, decrypt {dec_us} µs"))
}

fn dm_envelope() -> Result<String, String> {
    let v: Value = serde_json::from_str(DM).map_err(|e| e.to_string())?;
    let c = v["cases"].as_array().ok_or("no cases")?.iter().find(|c| c["name"] == "encrypt-replay-worked-example").ok_or("no replay case")?;
    let r = &c["recipient_device_used"];
    let device_id = s(r, "device_id")?;
    let spk: [u8; 32] = h(&s(r, "spk_priv_hex_for_recomputing_ecdh")?)?;
    let otp_id = r["otp_id"].as_u64().ok_or("otp_id")? as u32;
    let otp: [u8; 32] = h(&s(r, "otp_priv_hex_for_recomputing_ecdh")?)?;
    let desktop = s(c, "envelope_b64")?;

    let t = Instant::now();
    let d = envelope::decrypt_v3(&desktop, &device_id, &spk, |id| (id == otp_id).then(|| Zeroizing::new(otp))).map_err(|e| e.to_string())?;
    let dec_us = t.elapsed().as_micros();

    let rnd = &c["captured_randomness"];
    let randomness = EncryptRandomness {
        ephemeral_priv: h(&s(&rnd["ephemeral_x25519_keypair"], "priv_hex")?)?,
        content_key: h(&s(rnd, "content_key_hex_PRE_ZERO")?)?,
        wrap_ivs: vec![h(&s(rnd, "wrap_iv_hex")?)?],
        content_iv: h(&s(rnd, "content_iv_hex")?)?,
    };
    let bundle = &v["parties"]["recipient_device_1"]["bundle"];
    let device = RecipientDevice {
        device_id,
        identity_pub_b64: s(bundle, "identity_key_pub_b64")?,
        spk_pub_b64: s(r, "spk_pub_b64")?,
        spk_sig_b64: s(&bundle["signed_prekey"], "sig_b64")?,
        otp: Some((otp_id, s(r, "otp_pub_b64")?)),
    };
    let signing = keys::ed25519_signing_key(&hex::decode(s(c, "sender_identity_priv_hex")?).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let sender = SenderIdentity {
        signing_key: &signing,
        identity_pub_b64: &d.sender_identity_pub_b64,
        user_id: d.sender_user_id.as_deref().ok_or("no sender user")?,
        device_id: d.sender_device_id.as_deref(),
    };
    let t = Instant::now();
    let ours = envelope::encrypt_for_devices(&d.content_json, &sender, &[device], Some(&randomness)).map_err(|e| e.to_string())?;
    let enc_us = t.elapsed().as_micros();
    if ours.envelope_b64 != desktop {
        return Err("envelope differs from desktop".into());
    }
    Ok(format!("DM envelope v:3 byte-exact with desktop; decrypt {dec_us} µs, encrypt {enc_us} µs"))
}

fn json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

fn channel_binding() -> Result<String, String> {
    let v = json(CHANNEL)?;
    let mut ring = ChannelKeyring::new();
    for k in v["keys"].as_array().ok_or("no keys")? {
        ring.set(&s(k, "channel_id")?, k["epoch"].as_i64().ok_or("epoch")?, &s(k, "key_b64")?, "2030-01-01T00:00:00.000Z", None)
            .map_err(|e| e.to_string())?;
    }
    let cases = v["decrypt_cases"].as_array().ok_or("no cases")?;
    for c in cases {
        let a = &c["arrival"];
        let (channel_id, uid, did) = (s(a, "channel_id")?, a["sender_user_id"].as_str(), a["sender_device_id"].as_str());
        let (nonce, ct, sig, pk) = (s(a, "nonce_b64")?, s(a, "ciphertext_b64")?, s(a, "signature_b64")?, s(a, "sender_identity_pub_b64")?);
        let arrival = ChannelArrival {
            channel_id: &channel_id,
            epoch: a["epoch"].as_u64().ok_or("epoch")? as u32,
            nonce_b64: &nonce,
            ciphertext_b64: &ct,
            signature_b64: &sig,
            sender_identity_pub_b64: &pk,
            sender_user_id: uid,
            sender_device_id: did,
        };
        let got = channel::open_channel_message(&arrival, |e| ring.key(&channel_id, e));
        let e = &c["expect"];
        let ok = match (&got, e["ok"].as_bool()) {
            (Ok(o), Some(true)) => o.content_json == s(e, "content_json")?,
            (Err(err), Some(false)) => err.to_string() == s(e, "error")?,
            _ => false,
        };
        if !ok {
            return Err(format!("{}: got {got:?}", s(c, "name")?));
        }
    }
    Ok(format!("{} channel cases (binding, relabel, replay shape) match desktop G4", cases.len()))
}

fn backup_v3() -> Result<String, String> {
    let v = json(BACKUP)?;
    let g = &v["generation_2_in_place_update"];
    let file = from_b64(&s(g, "container_b64")?).map_err(|e| e.to_string())?;
    let t = Instant::now();
    let opened = backup_container::open_container(&file, &s(&v, "password")?, None).map_err(|e| e.to_string())?;
    let kdf_ms = t.elapsed().as_millis();
    for r in &opened.index.records {
        let bytes = opened.read_bytes(&file, &r.id).map_err(|e| e.to_string())?;
        if backup_container::sha256_hex(&bytes) != r.hash {
            return Err(format!("record {} differs", r.id));
        }
    }
    Ok(format!("desktop v3 backup opens, {} records verify; PBKDF2-SHA512 600k {kdf_ms} ms", opened.index.records.len()))
}

fn safety_and_contact_codes() -> Result<String, String> {
    let sn = json(SAFETY)?;
    for c in sn["cases"].as_array().ok_or("no cases")? {
        if verification::safety_number(&s(c, "pub_a_b64")?, &s(c, "pub_b_b64")?) != s(c, "safety_number_computed_a_then_b")? {
            return Err(format!("safety number {}", s(c, "name")?));
        }
    }
    let cc = json(CONTACT)?;
    let mut n = 0;
    for c in cc["cases"].as_array().ok_or("no cases")? {
        if let (Some(code), Some(pubs)) = (c["code"].as_str(), c["device_pubs_b64"].as_array()) {
            let pubs: Vec<&str> = pubs.iter().filter_map(Value::as_str).collect();
            if verification::contact_code(&s(c, "user_id")?, &pubs).map_err(|e| e.to_string())? != code {
                return Err(format!("contact code {}", s(c, "name")?));
            }
            n += 1;
        }
    }
    Ok(format!("{} safety numbers and {n} contact codes match desktop", sn["cases"].as_array().map_or(0, Vec::len)))
}

fn proofs_pow_attest() -> Result<String, String> {
    let p = json(PROOF)?;
    for c in p["cases"].as_array().ok_or("no cases")? {
        let (i, Some(verify)) = (&c["inputs"], c.get("verify")) else { continue };
        let ok = identity::verify_register_proof(
            &s(i, "userId")?,
            &s(i, "identityKeyB64")?,
            &s(c, "signature_b64")?,
            i["proofTs"].as_i64().ok_or("ts")?,
            verify["nowSec"].as_i64().ok_or("now")?,
        );
        if !ok {
            return Err(format!("device proof {}", s(c, "name")?));
        }
    }
    let pw = json(POW)?;
    let c = pw["cases"].as_array().ok_or("no cases")?.iter().find(|c| c["name"] == "difficulty-12").ok_or("no d12")?;
    let t = Instant::now();
    let nonce = pow::solve(&s(c, "challenge_token")?, 12, |_| true).map_err(|e| e.to_string())?;
    let pow_us = t.elapsed().as_micros();
    if nonce != s(c, "solved_nonce")? {
        return Err(format!("PoW nonce {nonce}"));
    }
    let at = json(ATTEST)?;
    for c in at["cases"].as_array().ok_or("no cases")? {
        let i = &c["inputs"];
        let tok = attestation::attestation_token(&s(i, "secret")?, i["unixSecs"].as_i64().ok_or("ts")? * 1000);
        if tok.as_deref() != c["token_b64"].as_str() {
            return Err(format!("attestation {}", s(c, "name")?));
        }
    }
    Ok(format!("device proofs, attestation tokens match the API; PoW d12 solved in {pow_us} µs ({nonce} hashes)"))
}

/// Run every case. Never panics across the FFI boundary: a failure is a failed case.
#[uniffi::export]
pub fn run_crypto_self_test() -> SelfTestReport {
    let cases = vec![
        case("KDF: per-account subkeys", kdf_subkeys),
        case("Attachment: 1 MiB AES-256-GCM", attachment_1mib),
        case("DM envelope v:3", dm_envelope),
        case("Channel messages: v2 binding", channel_binding),
        case("Backup container v3", backup_v3),
        case("Safety numbers + contact codes", safety_and_contact_codes),
        case("Device proof, PoW, attestation", proofs_pow_attest),
    ];
    let passed = cases.iter().filter(|c| c.passed).count() as u32;
    SelfTestReport { passed, failed: cases.len() as u32 - passed, cases }
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_test_passes_on_the_host() {
        let r = super::run_crypto_self_test();
        for c in &r.cases {
            assert!(c.passed, "{}: {}", c.name, c.detail);
        }
        assert_eq!(r.failed, 0);
    }
}
