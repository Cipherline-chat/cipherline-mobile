//! Reader for Tencent MMKV files written in AES-256 mode (react-native-mmkv 4, the React Native
//! app's key/value store). Read-only: nothing here ever writes a file. Format notes are in
//! `docs/MIGRATION.md` §1; the layout comes from MMKV core (`MMKVMetaInfo.hpp`, `MMKV_IO.cpp`,
//! `MiniPBCoder.cpp`, `AESCrypt.cpp`).
use std::collections::HashMap;
use std::path::Path;

use aes::cipher::{BlockEncrypt, KeyInit};
use aes::Aes256;
use zeroize::Zeroizing;

#[derive(Debug, PartialEq, Eq)]
pub enum MmkvError {
    /// Data or meta file missing/unreadable.
    Missing,
    /// Too short, impossible sizes, or a CRC that does not match: do not trust the content.
    Corrupt(&'static str),
}

const HEADER: usize = 4;
const META_ACTUAL_SIZE: usize = 28;
const META_MIN: usize = 32;
const VERSION_RANDOM_IV: u32 = 2;
const VERSION_ACTUAL_SIZE: u32 = 3;

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// AES-CFB128 decrypt (the whole stream, from the first byte), in place. The cipher is only ever
/// used in its ENCRYPT direction (CFB feeds the previous ciphertext block through the block cipher).
fn cfb128_decrypt(key32: &[u8; 32], iv: [u8; 16], data: &mut [u8]) {
    let cipher = Aes256::new(key32.into());
    let mut feedback = iv;
    for chunk in data.chunks_mut(16) {
        let mut ks = aes::Block::clone_from_slice(&feedback);
        cipher.encrypt_block(&mut ks);
        let mut next = [0u8; 16];
        next[..chunk.len()].copy_from_slice(chunk); // ciphertext, before it is overwritten
        for (b, k) in chunk.iter_mut().zip(ks.iter()) {
            *b ^= k;
        }
        feedback = next;
    }
}

fn varint(b: &[u8], pos: &mut usize) -> Option<usize> {
    let mut out: u64 = 0;
    for shift in (0..35).step_by(7) {
        let byte = *b.get(*pos)?;
        *pos += 1;
        out |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return usize::try_from(out).ok();
        }
    }
    None
}

fn take<'a>(b: &'a [u8], pos: &mut usize, len: usize) -> Option<&'a [u8]> {
    let end = pos.checked_add(len)?;
    let s = b.get(*pos..end)?;
    *pos = end;
    Some(s)
}

/// The decrypted key → raw value bytes of one instance. Values that are MMKV strings are the
/// protobuf-framed `varint len ‖ utf8`; [`get_string`] unwraps them.
pub struct Mmkv {
    map: HashMap<String, Zeroizing<Vec<u8>>>,
}

impl Mmkv {
    /// Open instance `id` under `dir` with the instance's encryption key text (its UTF-8 bytes,
    /// zero-padded to 32, are the AES-256 key).
    pub fn open(dir: &Path, id: &str, key_text: &str) -> Result<Self, MmkvError> {
        let data = std::fs::read(dir.join(id)).map_err(|_| MmkvError::Missing)?;
        let meta = std::fs::read(dir.join(format!("{id}.crc"))).map_err(|_| MmkvError::Missing)?;
        Self::parse(&data, &meta, key_text.as_bytes())
    }

    pub fn parse(data: &[u8], meta: &[u8], key: &[u8]) -> Result<Self, MmkvError> {
        if meta.len() < META_MIN || data.len() < HEADER {
            return Err(MmkvError::Corrupt("too short"));
        }
        let version = u32_at(meta, 4);
        let actual = if version >= VERSION_ACTUAL_SIZE { u32_at(meta, META_ACTUAL_SIZE) } else { u32_at(data, 0) } as usize;
        if actual == 0 {
            return Ok(Self { map: HashMap::new() });
        }
        let end = HEADER.checked_add(actual).filter(|e| *e <= data.len()).ok_or(MmkvError::Corrupt("size"))?;
        let payload = &data[HEADER..end];
        if crc32fast::hash(payload) != u32_at(meta, 0) {
            return Err(MmkvError::Corrupt("crc"));
        }
        let mut key32 = Zeroizing::new([0u8; 32]);
        let n = key.len().min(32);
        key32[..n].copy_from_slice(&key[..n]);
        let mut iv = [0u8; 16];
        if version >= VERSION_RANDOM_IV {
            iv.copy_from_slice(&meta[12..28]);
        } else {
            iv.copy_from_slice(&key32[..16]);
        }
        let mut plain = Zeroizing::new(payload.to_vec());
        cfb128_decrypt(&key32, iv, &mut plain);

        let mut pos = 0usize;
        varint(&plain, &mut pos).ok_or(MmkvError::Corrupt("dictionary length"))?;
        let mut map: HashMap<String, Zeroizing<Vec<u8>>> = HashMap::new();
        while pos < plain.len() {
            let klen = varint(&plain, &mut pos).ok_or(MmkvError::Corrupt("key length"))?;
            let kb = take(&plain, &mut pos, klen).ok_or(MmkvError::Corrupt("key"))?;
            if klen == 0 {
                continue;
            }
            let vlen = varint(&plain, &mut pos).ok_or(MmkvError::Corrupt("value length"))?;
            let vb = take(&plain, &mut pos, vlen).ok_or(MmkvError::Corrupt("value"))?;
            // A wrong key decrypts to noise: a key that is not valid UTF-8 means "not our data".
            let k = std::str::from_utf8(kb).map_err(|_| MmkvError::Corrupt("key encoding (wrong key?)"))?.to_owned();
            if vlen == 0 {
                map.remove(&k);
            } else {
                map.insert(k, Zeroizing::new(vb.to_vec()));
            }
        }
        Ok(Self { map })
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.map.keys().map(String::as_str)
    }

    /// A string value (MMKV frames it as `varint len ‖ bytes`).
    pub fn get_string(&self, key: &str) -> Option<Zeroizing<String>> {
        let raw = self.map.get(key)?;
        let mut pos = 0;
        let len = varint(raw, &mut pos)?;
        let bytes = take(raw, &mut pos, len)?;
        if pos != raw.len() {
            return None;
        }
        std::str::from_utf8(bytes).ok().map(|s| Zeroizing::new(s.to_owned()))
    }
}

/// Test support: write an MMKV instance exactly as MMKV does (version 4 meta, random IV, one
/// AES-CFB128 stream, CRC over the ciphertext). Used to build fixtures; the real-device files
/// are the independent check.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;

    fn put_varint(out: &mut Vec<u8>, mut v: usize) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    pub fn write(dir: &Path, id: &str, key_text: &str, entries: &[(&str, &str)]) {
        let mut body = Vec::new();
        for (k, v) in entries {
            put_varint(&mut body, k.len());
            body.extend_from_slice(k.as_bytes());
            let mut val = Vec::new();
            put_varint(&mut val, v.len());
            val.extend_from_slice(v.as_bytes());
            put_varint(&mut body, val.len());
            body.extend_from_slice(&val);
        }
        let mut plain = Vec::new();
        put_varint(&mut plain, body.len());
        plain.extend_from_slice(&body);

        let mut key32 = [0u8; 32];
        key32[..key_text.len().min(32)].copy_from_slice(&key_text.as_bytes()[..key_text.len().min(32)]);
        let iv: [u8; 16] = *b"0123456789abcdef";
        // CFB128 encrypt
        let cipher = Aes256::new((&key32).into());
        let mut feedback = iv;
        let mut enc = plain.clone();
        for chunk in enc.chunks_mut(16) {
            let mut ks = aes::Block::clone_from_slice(&feedback);
            cipher.encrypt_block(&mut ks);
            for (b, k) in chunk.iter_mut().zip(ks.iter()) {
                *b ^= k;
            }
            let mut next = [0u8; 16];
            next[..chunk.len()].copy_from_slice(chunk);
            feedback = next;
        }
        let mut file = vec![0u8; HEADER];
        file[..4].copy_from_slice(&(enc.len() as u32).to_le_bytes());
        file.extend_from_slice(&enc);
        let padded = file.len().div_ceil(4096) * 4096;
        file.resize(padded, 0); // MMKV pads to a page multiple
        let mut meta = vec![0u8; 4096];
        meta[0..4].copy_from_slice(&crc32fast::hash(&enc).to_le_bytes());
        meta[4..8].copy_from_slice(&4u32.to_le_bytes());
        meta[12..28].copy_from_slice(&iv);
        meta[28..32].copy_from_slice(&(enc.len() as u32).to_le_bytes());
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(id), file).unwrap();
        std::fs::write(dir.join(format!("{id}.crc")), meta).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_wrong_key() {
        let d = tempfile::tempdir().unwrap();
        fixture::write(d.path(), "cl-keys-u1", "0123456789abcdef0123456789abcdef", &[("identity_priv", "aa11"), ("otp_max_id", "100"), ("long", &"x".repeat(300))]);
        let m = Mmkv::open(d.path(), "cl-keys-u1", "0123456789abcdef0123456789abcdef").unwrap();
        assert_eq!(m.get_string("identity_priv").unwrap().as_str(), "aa11");
        assert_eq!(m.get_string("otp_max_id").unwrap().as_str(), "100");
        assert_eq!(m.get_string("long").unwrap().len(), 300);
        assert!(m.get_string("nope").is_none());
        // Wrong key: decrypts to noise, which must be refused, never returned as data.
        assert!(Mmkv::open(d.path(), "cl-keys-u1", "ffffffffffffffffffffffffffffffff").is_err());
    }

    #[test]
    fn tampered_payload_fails_crc() {
        let d = tempfile::tempdir().unwrap();
        fixture::write(d.path(), "a", "k".repeat(32).as_str(), &[("x", "y")]);
        let mut f = std::fs::read(d.path().join("a")).unwrap();
        f[6] ^= 1;
        std::fs::write(d.path().join("a"), f).unwrap();
        assert_eq!(Mmkv::open(d.path(), "a", &"k".repeat(32)).err(), Some(MmkvError::Corrupt("crc")));
    }
}
