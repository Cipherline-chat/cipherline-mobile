//! TEST / DEV TOOL ONLY: a SOFTWARE ("virtual") WebAuthn authenticator, so the passkey flows can be driven with no phone, no Credential Manager and no
//! AuthenticationServices. It plays the part of the platform: it takes the server's WebAuthn options JSON and returns the credential JSON a real platform
//! returns.
//!
//! What it really does: builds genuine WebAuthn objects (`clientDataJSON`, `authenticatorData` with rpIdHash / flags / counter, a COSE public key, an
//! attestationObject with `fmt: none`) and signs assertions with a real Ed25519 key (COSE alg -8, EdDSA, which WebAuthn allows and the server's library
//! accepts), so the FAKE server's verification is a real signature check over real bytes.
//! What is faked: there is no secure hardware, no attestation (`none`), no user-verification prompt (`uv` is a switch), no transports beyond `internal`, and
//! credentials live in a JSON file in the cl-cli home (plaintext seeds: a dev tool, never a shipped build). A production platform uses ES256 or RS256 and
//! its own keystore.
use ed25519_dalek::{Signer, SigningKey};
use rand_core::{OsRng, RngCore};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use cl_crypto::encoding::{b64_nopad, from_b64_node, from_hex, hex};

pub(crate) fn b64u(b: &[u8]) -> String { b64_nopad(b).replace('+', "-").replace('/', "_") }
pub(crate) fn unb64u(s: &str) -> Vec<u8> { from_b64_node(&s.trim_end_matches('=').replace('-', "+").replace('_', "/")) }

/// A deliberately tiny CBOR (RFC 8949): definite lengths, unsigned / negative ints, byte and text strings, arrays, maps. All WebAuthn needs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cbor { Int(i64), Bytes(Vec<u8>), Text(String), Array(Vec<Cbor>), Map(Vec<(Cbor, Cbor)>) }

impl Cbor {
    fn head(out: &mut Vec<u8>, major: u8, n: u64) {
        let m = major << 5;
        match n {
            0..=23 => out.push(m | n as u8),
            24..=0xff => { out.push(m | 24); out.push(n as u8) }
            0x100..=0xffff => { out.push(m | 25); out.extend_from_slice(&(n as u16).to_be_bytes()) }
            _ => { out.push(m | 26); out.extend_from_slice(&(n as u32).to_be_bytes()) }
        }
    }
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Cbor::Int(i) if *i >= 0 => Self::head(out, 0, *i as u64),
            Cbor::Int(i) => Self::head(out, 1, (-1 - *i) as u64),
            Cbor::Bytes(b) => { Self::head(out, 2, b.len() as u64); out.extend_from_slice(b) }
            Cbor::Text(t) => { Self::head(out, 3, t.len() as u64); out.extend_from_slice(t.as_bytes()) }
            Cbor::Array(a) => { Self::head(out, 4, a.len() as u64); for x in a { x.encode(out) } }
            Cbor::Map(m) => { Self::head(out, 5, m.len() as u64); for (k, v) in m { k.encode(out); v.encode(out) } }
        }
    }
    pub(crate) fn decode(b: &[u8]) -> Option<Cbor> { let mut i = 0; let v = Self::dec(b, &mut i)?; (i == b.len()).then_some(v) }
    fn dec(b: &[u8], i: &mut usize) -> Option<Cbor> {
        let ib = *b.get(*i)?; *i += 1;
        let (major, add) = (ib >> 5, ib & 31);
        let n: u64 = match add {
            0..=23 => add as u64,
            24 => { let v = *b.get(*i)? as u64; *i += 1; v }
            25 => { let v = u16::from_be_bytes(b.get(*i..*i + 2)?.try_into().ok()?) as u64; *i += 2; v }
            26 => { let v = u32::from_be_bytes(b.get(*i..*i + 4)?.try_into().ok()?) as u64; *i += 4; v }
            _ => return None,
        };
        Some(match major {
            0 => Cbor::Int(n as i64),
            1 => Cbor::Int(-1 - n as i64),
            2 => { let v = b.get(*i..*i + n as usize)?.to_vec(); *i += n as usize; Cbor::Bytes(v) }
            3 => { let v = String::from_utf8(b.get(*i..*i + n as usize)?.to_vec()).ok()?; *i += n as usize; Cbor::Text(v) }
            4 => Cbor::Array((0..n).map(|_| Self::dec(b, i)).collect::<Option<_>>()?),
            5 => Cbor::Map((0..n).map(|_| Some((Self::dec(b, i)?, Self::dec(b, i)?))).collect::<Option<_>>()?),
            _ => return None,
        })
    }
    pub(crate) fn get(&self, key: &str) -> Option<&Cbor> {
        let Cbor::Map(m) = self else { return None };
        m.iter().find(|(k, _)| matches!(k, Cbor::Text(t) if t == key)).map(|(_, v)| v)
    }
    pub(crate) fn int_key(&self, key: i64) -> Option<&Cbor> {
        let Cbor::Map(m) = self else { return None };
        m.iter().find(|(k, _)| matches!(k, Cbor::Int(i) if *i == key)).map(|(_, v)| v)
    }
}

#[derive(Clone)]
struct Cred { id: Vec<u8>, seed: [u8; 32], rp_id: String, user_handle: Vec<u8>, counter: u32 }

pub struct SoftAuthenticator {
    /// The `origin` written into `clientDataJSON`: `https://cipherline.chat` by default (what iOS / a browser send; Android sends an `android:apk-key-hash:` origin).
    pub origin: String,
    /// Report the user-verified flag (a real platform always does after biometric / PIN). `false` makes the server refuse the response.
    pub uv: bool,
    creds: Vec<Cred>,
    fixed_id: Option<Vec<u8>>,
    ignore_exclude: bool,
}

impl Default for SoftAuthenticator { fn default() -> Self { Self::new("https://cipherline.chat") } }

fn bad<T>(m: &str) -> Result<T, String> { Err(m.to_owned()) }

impl SoftAuthenticator {
    pub fn new(origin: &str) -> Self { Self { origin: origin.into(), uv: true, creds: vec![], fixed_id: None, ignore_exclude: false } }

    /// Test hook: the next credential gets this id (a duplicate of one the server already holds).
    pub fn force_next_credential_id(&mut self, id: &str) { self.fixed_id = Some(unb64u(id)); }
    /// Test hook: ignore `excludeCredentials` (a platform that would have refused first).
    pub fn ignore_exclude_list(&mut self) { self.ignore_exclude = true; }

    pub fn credential_ids(&self) -> Vec<String> { self.creds.iter().map(|c| b64u(&c.id)).collect() }

    /// Make the next assertion for this credential report a counter that did not advance (a cloned authenticator): the server flags it.
    pub fn rewind_counter(&mut self, id: &str) { if let Some(c) = self.creds.iter_mut().find(|c| b64u(&c.id) == id) { c.counter = 0; } }

    pub fn to_json(&self) -> String {
        json!({ "origin": self.origin, "creds": self.creds.iter().map(|c| json!({ "id": b64u(&c.id), "seed": hex(&c.seed), "rp_id": c.rp_id, "user_handle": b64u(&c.user_handle), "counter": c.counter })).collect::<Vec<_>>() }).to_string()
    }

    pub fn from_json(j: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(j).ok()?;
        let creds = v.get("creds")?.as_array()?.iter().map(|c| Some(Cred {
            id: unb64u(c.get("id")?.as_str()?), seed: from_hex(c.get("seed")?.as_str()?).ok()?.try_into().ok()?, rp_id: c.get("rp_id")?.as_str()?.into(),
            user_handle: unb64u(c.get("user_handle")?.as_str()?), counter: c.get("counter")?.as_u64()? as u32,
        })).collect::<Option<Vec<_>>>()?;
        Some(Self { origin: v.get("origin")?.as_str()?.into(), uv: true, creds, fixed_id: None, ignore_exclude: false })
    }

    fn client_data(&self, kind: &str, challenge: &str) -> Vec<u8> {
        json!({ "type": kind, "challenge": challenge, "origin": self.origin, "crossOrigin": false }).to_string().into_bytes()
    }

    fn flags(&self, base: u8) -> u8 { if self.uv { base | 0x04 } else { base } }

    /// `navigator.credentials.create`: `PublicKeyCredentialCreationOptionsJSON` in, `RegistrationResponseJSON` out.
    pub fn create(&mut self, options_json: &str) -> Result<String, String> {
        let o: Value = serde_json::from_str(options_json).map_err(|e| e.to_string())?;
        let challenge = o.get("challenge").and_then(Value::as_str).ok_or("no challenge")?;
        let rp_id = o.pointer("/rp/id").and_then(Value::as_str).ok_or("no rp.id")?;
        let handle = unb64u(o.pointer("/user/id").and_then(Value::as_str).ok_or("no user.id")?);
        let algs = o.get("pubKeyCredParams").and_then(Value::as_array).ok_or("no pubKeyCredParams")?;
        if !algs.iter().any(|a| a.get("alg").and_then(Value::as_i64) == Some(-8)) { return bad("NotSupportedError: this authenticator only does EdDSA"); }
        let excluded: Vec<Vec<u8>> = o.get("excludeCredentials").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("id").and_then(Value::as_str)).map(unb64u).collect();
        if !self.ignore_exclude && self.creds.iter().any(|c| excluded.contains(&c.id)) { return bad("InvalidStateError: a credential for this account is already here"); }
        let id = self.fixed_id.take().unwrap_or_else(|| { let mut b = vec![0u8; 32]; OsRng.fill_bytes(&mut b); b });
        let mut seed = [0u8; 32];
        OsRng.fill_bytes(&mut seed);
        let x = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
        let cose = Cbor::Map(vec![(Cbor::Int(1), Cbor::Int(1)), (Cbor::Int(3), Cbor::Int(-8)), (Cbor::Int(-1), Cbor::Int(6)), (Cbor::Int(-2), Cbor::Bytes(x.to_vec()))]);
        let mut auth = Sha256::digest(rp_id.as_bytes()).to_vec();
        auth.push(self.flags(0x01 | 0x40)); // UP, UV, AT
        auth.extend_from_slice(&0u32.to_be_bytes());
        auth.extend_from_slice(&[0u8; 16]); // AAGUID: none
        auth.extend_from_slice(&(id.len() as u16).to_be_bytes());
        auth.extend_from_slice(&id);
        cose.encode(&mut auth);
        let mut att = vec![];
        Cbor::Map(vec![(Cbor::Text("fmt".into()), Cbor::Text("none".into())), (Cbor::Text("attStmt".into()), Cbor::Map(vec![])), (Cbor::Text("authData".into()), Cbor::Bytes(auth))]).encode(&mut att);
        let resp = json!({
            "id": b64u(&id), "rawId": b64u(&id), "type": "public-key", "authenticatorAttachment": "platform", "clientExtensionResults": {},
            "response": { "clientDataJSON": b64u(&self.client_data("webauthn.create", challenge)), "attestationObject": b64u(&att), "transports": ["internal"] },
        });
        self.creds.push(Cred { id, seed, rp_id: rp_id.into(), user_handle: handle, counter: 0 });
        Ok(resp.to_string())
    }

    /// `navigator.credentials.get`: `PublicKeyCredentialRequestOptionsJSON` in, `AuthenticationResponseJSON` out.
    pub fn get(&mut self, options_json: &str) -> Result<String, String> {
        let o: Value = serde_json::from_str(options_json).map_err(|e| e.to_string())?;
        let challenge = o.get("challenge").and_then(Value::as_str).ok_or("no challenge")?;
        let rp_id = o.get("rpId").and_then(Value::as_str).ok_or("no rpId")?;
        let allowed: Vec<Vec<u8>> = o.get("allowCredentials").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.get("id").and_then(Value::as_str)).map(unb64u).collect();
        let uv = self.uv;
        let client = self.client_data("webauthn.get", challenge);
        let cred = self.creds.iter_mut().find(|c| c.rp_id == rp_id && (allowed.is_empty() || allowed.contains(&c.id))).ok_or("NotAllowedError: no passkey for this site")?;
        cred.counter += 1;
        let mut auth = Sha256::digest(rp_id.as_bytes()).to_vec();
        auth.push(if uv { 0x05 } else { 0x01 }); // UP (+UV)
        auth.extend_from_slice(&cred.counter.to_be_bytes());
        let mut msg = auth.clone();
        msg.extend_from_slice(&Sha256::digest(&client));
        let sig = SigningKey::from_bytes(&cred.seed).sign(&msg).to_bytes();
        Ok(json!({
            "id": b64u(&cred.id), "rawId": b64u(&cred.id), "type": "public-key", "authenticatorAttachment": "platform", "clientExtensionResults": {},
            "response": { "clientDataJSON": b64u(&client), "authenticatorData": b64u(&auth), "signature": b64u(&sig), "userHandle": b64u(&cred.user_handle) },
        }).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbor_round_trips_what_webauthn_uses() {
        let v = Cbor::Map(vec![(Cbor::Int(1), Cbor::Int(1)), (Cbor::Int(3), Cbor::Int(-8)), (Cbor::Int(-2), Cbor::Bytes(vec![7; 32])), (Cbor::Text("k".into()), Cbor::Array(vec![Cbor::Text("x".into()), Cbor::Int(300)]))]);
        let mut b = vec![]; v.encode(&mut b);
        assert_eq!(Cbor::decode(&b), Some(v));
        assert_eq!(&b[..3], &[0xa4, 0x01, 0x01], "a map of four starts a4 01 01");
        assert!(Cbor::decode(&[0xa1, 0x01]).is_none(), "a truncated map is refused");
    }
}
