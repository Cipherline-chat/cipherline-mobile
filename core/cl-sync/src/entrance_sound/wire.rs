//! Custom entrance sound on the call's data channel (desktop `wire.ts`): the packet format and its
//! encryption. LiveKit data packets are not protected for us (a receiver cannot tell an encrypted data packet
//! from a plaintext one), so every chunk is sealed here and nothing is sent without a call key.
//!
//! Key: `HKDF-SHA256(ikm = the call's 32-byte media key, salt = empty, info = "cipherline/entrance-sound/v1")`,
//! domain-separated from the media key so no GCM nonce is ever shared with the frame encryption.
//!
//! Packet:
//! ```text
//!   0  4  magic "CLES"        4  1  version (1)      5 16  content id (raw)
//!  21  1  chunk index         22  1  chunk total     23 12  nonce (fresh random per packet)
//!  35  -  AES-256-GCM(chunk) incl. 16-byte tag
//! ```
//! AAD = bytes 0..22 (magic, version, id, index, total) || UTF-8(sender identity), so a chunk cannot be moved
//! to another id / position / total, or replayed as someone else's.
use cl_crypto::blob;
use hkdf::Hkdf;
use sha2::Sha256;

use super::{is_content_id, MAX_ENCODED_BYTES};

pub const TOPIC: &str = "cl-entrance-sound";
pub const WIRE_VERSION: u8 = 1;
pub const HKDF_INFO: &str = "cipherline/entrance-sound/v1";
pub const CHUNK_BYTES: usize = 8 * 1024;
pub const MAX_CHUNKS: usize = MAX_ENCODED_BYTES.div_ceil(CHUNK_BYTES);
const MAGIC: [u8; 4] = *b"CLES";
pub const HEADER_BYTES: usize = 23;
const NONCE_BYTES: usize = 12;
const TAG_BYTES: usize = 16;
pub const MAX_PACKET_BYTES: usize = HEADER_BYTES + NONCE_BYTES + CHUNK_BYTES + TAG_BYTES;

/// The AES-GCM key for entrance sounds in a call, from the call's media key (base64, 32 bytes).
pub fn derive_key(call_key_b64: &str) -> Option<Vec<u8>> {
    let raw = cl_crypto::encoding::from_b64(call_key_b64).ok().filter(|k| k.len() == 32)?;
    let hk = Hkdf::<Sha256>::new(None, &raw);
    let mut out = vec![0u8; 32];
    hk.expand(HKDF_INFO.as_bytes(), &mut out).ok()?;
    Some(out)
}

fn hex_to_bytes(h: &str) -> Vec<u8> {
    (0..h.len() / 2).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect()
}

fn header(id: &str, index: u8, total: u8) -> Vec<u8> {
    let mut h = Vec::with_capacity(HEADER_BYTES);
    h.extend_from_slice(&MAGIC);
    h.push(WIRE_VERSION);
    h.extend(hex_to_bytes(id));
    h.push(index);
    h.push(total);
    h
}

fn aad(head: &[u8], sender: &str) -> Vec<u8> {
    [head, sender.as_bytes()].concat()
}

/// Split `bytes` into sealed packets from `sender` (the LOCAL identity).
pub fn seal_sound(key: &[u8], id: &str, bytes: &[u8], sender: &str) -> Result<Vec<Vec<u8>>, String> {
    if !is_content_id(id) {
        return Err("bad id".into());
    }
    if bytes.is_empty() || bytes.len() > MAX_ENCODED_BYTES {
        return Err("bad size".into());
    }
    if sender.is_empty() {
        return Err("no identity".into());
    }
    let total = bytes.len().div_ceil(CHUNK_BYTES);
    let mut out = Vec::with_capacity(total);
    for i in 0..total {
        let head = header(id, i as u8, total as u8);
        let nonce = blob::generate_iv();
        let chunk = &bytes[i * CHUNK_BYTES..((i + 1) * CHUNK_BYTES).min(bytes.len())];
        let ct = blob::seal_aad(key, &nonce, chunk, &aad(&head, sender)).map_err(|e| e.to_string())?;
        let mut pkt = head;
        pkt.extend_from_slice(&nonce);
        pkt.extend_from_slice(&ct);
        out.push(pkt);
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketHeader {
    pub id: String,
    pub index: u8,
    pub total: u8,
}

/// Cheap structural parse (no crypto): None for anything that is not one of ours.
pub fn parse_header(pkt: &[u8]) -> Option<PacketHeader> {
    if pkt.len() < HEADER_BYTES + NONCE_BYTES + TAG_BYTES + 1 || pkt.len() > MAX_PACKET_BYTES {
        return None;
    }
    if pkt[..4] != MAGIC || pkt[4] != WIRE_VERSION {
        return None;
    }
    let (index, total) = (pkt[21], pkt[22]);
    if total < 1 || total as usize > MAX_CHUNKS || index >= total {
        return None;
    }
    Some(PacketHeader { id: pkt[5..21].iter().map(|b| format!("{b:02x}")).collect(), index, total })
}

/// Open one packet from `sender`; None when it does not authenticate.
pub fn open_packet(key: &[u8], pkt: &[u8], sender: &str) -> Option<(PacketHeader, Vec<u8>)> {
    let h = parse_header(pkt)?;
    if sender.is_empty() {
        return None;
    }
    let pt = blob::open_aad(key, &pkt[HEADER_BYTES..HEADER_BYTES + NONCE_BYTES], &pkt[HEADER_BYTES + NONCE_BYTES..], &aad(&pkt[..HEADER_BYTES], sender)).ok()?;
    let chunk = pt.to_vec();
    // Every chunk but the last is exactly CHUNK_BYTES; none is empty or bigger.
    if chunk.is_empty() || chunk.len() > CHUNK_BYTES {
        return None;
    }
    if (h.index as usize) < h.total as usize - 1 && chunk.len() != CHUNK_BYTES {
        return None;
    }
    Some((h, chunk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cl_crypto::encoding::b64;

    fn key() -> Vec<u8> {
        derive_key(&b64(&[7u8; 32])).unwrap()
    }

    #[test]
    fn key_derivation_is_domain_separated_and_strict() {
        let k = key();
        assert_eq!(k.len(), 32);
        assert_ne!(k, vec![7u8; 32]);
        assert!(derive_key("short").is_none());
        assert!(derive_key(&b64(&[1u8; 16])).is_none());
    }

    #[test]
    fn seal_open_round_trip_in_chunks() {
        let id = "0123456789abcdef0123456789abcdef";
        let data: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        let pkts = seal_sound(&key(), id, &data, "user-a").unwrap();
        assert_eq!(pkts.len(), 3);
        let mut back = vec![];
        for (n, p) in pkts.iter().enumerate() {
            assert!(p.len() <= MAX_PACKET_BYTES);
            let (h, chunk) = open_packet(&key(), p, "user-a").unwrap();
            assert_eq!((h.id.as_str(), h.index as usize, h.total), (id, n, 3));
            back.extend(chunk);
        }
        assert_eq!(back, data);
    }

    #[test]
    fn a_chunk_cannot_be_replayed_as_someone_else_or_tampered() {
        let id = "0123456789abcdef0123456789abcdef";
        let pkts = seal_sound(&key(), id, &[9u8; 100], "user-a").unwrap();
        assert!(open_packet(&key(), &pkts[0], "user-b").is_none(), "AAD binds the sender");
        let mut bad = pkts[0].clone();
        bad[21] = 0; bad[22] = 2; // claim a different total
        assert!(open_packet(&key(), &bad, "user-a").is_none());
        let mut flip = pkts[0].clone();
        let n = flip.len();
        flip[n - 1] ^= 1;
        assert!(open_packet(&key(), &flip, "user-a").is_none());
        assert!(open_packet(&derive_key(&b64(&[8u8; 32])).unwrap(), &pkts[0], "user-a").is_none(), "wrong call key");
    }

    #[test]
    fn structure_rejects_foreign_packets() {
        assert!(parse_header(b"not ours").is_none());
        assert!(parse_header(&vec![0u8; MAX_PACKET_BYTES + 1]).is_none());
        assert!(seal_sound(&key(), "nope", &[1], "u").is_err());
        assert!(seal_sound(&key(), "0123456789abcdef0123456789abcdef", &vec![0; MAX_ENCODED_BYTES + 1], "u").is_err());
    }
}
