//! Screen Lock's PIN verifier — desktop `hooks/useScreenLock.ts`, byte for byte, so a verifier
//! made on one app opens on the other (and travels in a backup's `cipherline_screenlock_settings`).
//!
//! The PIN is never stored. A random 32-byte token is AES-256-GCM-encrypted under a key derived
//! from the PIN with PBKDF2-HMAC-SHA256 (210 000 rounds, 16-byte salt, 12-byte IV); checking a
//! PIN means decrypting that token, so a wrong PIN fails on the GCM tag. This is a local screen
//! gate with the threat model of the OS lock screen, not extra at-rest encryption.
use cl_crypto::blob;
use cl_crypto::encoding::{b64, from_b64};
use cl_crypto::kdf::backup_key_sha256;
use serde_json::{json, Value};

pub const PIN_ITERATIONS: u32 = 210_000;
pub const MAX_ATTEMPTS: u32 = 5;
pub const LOCKOUT_SECS: u32 = 30;
/// Desktop `TIMEOUT_OPTIONS` (minutes; 0 = manual only).
pub const TIMEOUT_MINUTES: [u32; 6] = [0, 1, 5, 15, 30, 60];

/// A PIN is 4 or 6 digits (the settings picker); anything else is refused.
pub fn valid_pin(pin: &str, length: u32) -> bool {
    (length == 4 || length == 6) && pin.len() == length as usize && pin.bytes().all(|b| b.is_ascii_digit())
}

/// A fresh verifier for `pin`, as desktop's JSON (`saltB64`, `ivB64`, `ctB64`, `iterations`).
pub fn make_verifier(pin: &str) -> Result<String, String> {
    let salt_src = blob::generate_file_key();
    let salt: [u8; 16] = salt_src[..16].try_into().expect("16 bytes");
    let token = blob::generate_file_key();
    let iv = blob::generate_iv();
    let key = backup_key_sha256(pin, &salt, PIN_ITERATIONS);
    let ct = blob::seal(key.as_ref(), &iv, token.as_ref()).map_err(|e| e.to_string())?;
    Ok(json!({ "saltB64": b64(&salt), "ivB64": b64(&iv), "ctB64": b64(&ct), "iterations": PIN_ITERATIONS }).to_string())
}

/// Whether `pin` opens `verifier`. A malformed verifier never opens (and never panics); the
/// iteration count is bounded so a hostile backup can't turn this into a CPU sink.
pub fn check_verifier(pin: &str, verifier: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(verifier) else { return false };
    let get = |k: &str| v.get(k).and_then(Value::as_str).and_then(|s| from_b64(s).ok());
    let (Some(salt), Some(iv), Some(ct)) = (get("saltB64"), get("ivB64"), get("ctB64")) else { return false };
    let iterations = v.get("iterations").and_then(Value::as_u64).unwrap_or(0);
    if !(1..=2_000_000).contains(&iterations) || salt.len() > 64 {
        return false;
    }
    let key = backup_key_sha256(pin, &salt, iterations as u32);
    blob::open(key.as_ref(), &iv, &ct).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifier_round_trip_and_wrong_pin() {
        let v = make_verifier("123456").unwrap();
        assert!(check_verifier("123456", &v));
        assert!(!check_verifier("123457", &v));
        assert!(!check_verifier("", &v));
    }

    #[test]
    fn malformed_verifiers_never_open() {
        assert!(!check_verifier("1234", "not json"));
        assert!(!check_verifier("1234", "{}"));
        assert!(!check_verifier("1234", r#"{"saltB64":"AAAA","ivB64":"AAAA","ctB64":"AAAA","iterations":999999999}"#));
    }

    #[test]
    fn pin_shapes() {
        assert!(valid_pin("1234", 4));
        assert!(valid_pin("123456", 6));
        assert!(!valid_pin("12345", 4));
        assert!(!valid_pin("12a4", 4));
        assert!(!valid_pin("123456", 5));
    }
}
