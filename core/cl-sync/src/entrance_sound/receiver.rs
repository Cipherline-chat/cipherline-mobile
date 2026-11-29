//! The receiving half of the in-call transfer (desktop `receiver.ts` + `assembler.ts`), free of LiveKit so every
//! rule is unit-tested. Order of checks per packet:
//!   1. structure ([`wire::parse_header`]) and a per-sender token bucket (1/s, burst 24) before any crypto;
//!   2. an id we already hold is not decrypted again;
//!   3. no call key -> nothing is accepted;
//!   4. each chunk must authenticate (AES-GCM; AAD = id, index, total, sender);
//!   5. bounded reassembly: <= 8 chunks / 64 KiB, ONE sound in flight per sender, <= 16 senders, 10 s timeout;
//!   6. the whole: size cap, WebM magic, SHA-256 prefix == the advertised id.
//! The caller then checks that id == the one in the sender's server personalization (`custom:<id>`), decodes
//! it, measures the listener gain, and calls [`EntranceReceiver::mark_have`]. Any failure: no sound.
use std::collections::{HashMap, HashSet};

use super::wire::{self, PacketHeader};
use super::{check_sound_bytes, MAX_ENCODED_BYTES};

pub const ASSEMBLY_TIMEOUT_MS: i64 = 10_000;
pub const MAX_PENDING: usize = 16;
pub const RATE_PER_SECOND: f64 = 1.0;
pub const RATE_BURST: f64 = 24.0;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    NotOurs,
    Rate,
    Have,
    NoKey,
    Auth,
    Pending,
    Duplicate,
    Bounds,
    Invalid,
    /// A whole, verified sound (hash == id): `(id, bytes)`.
    Complete(String, Vec<u8>),
}

impl Outcome {
    pub fn code(&self) -> &'static str {
        match self {
            Outcome::NotOurs => "not-ours",
            Outcome::Rate => "rate",
            Outcome::Have => "have",
            Outcome::NoKey => "no-key",
            Outcome::Auth => "auth",
            Outcome::Pending => "pending",
            Outcome::Duplicate => "duplicate",
            Outcome::Bounds => "bounds",
            Outcome::Invalid => "invalid",
            Outcome::Complete(..) => "complete",
        }
    }
}

struct Pending {
    id: String,
    total: usize,
    chunks: Vec<Option<Vec<u8>>>,
    got: usize,
    bytes: usize,
    started_at: i64,
}

#[derive(Default)]
pub struct EntranceReceiver {
    buckets: HashMap<String, (f64, i64)>,
    pending: HashMap<String, Pending>,
    have: HashSet<String>,
}

impl EntranceReceiver {
    pub fn new() -> Self {
        Self::default()
    }

    fn allow(&mut self, sender: &str, now: i64) -> bool {
        let b = self.buckets.entry(sender.to_owned()).or_insert((RATE_BURST, now));
        let elapsed = (now - b.1).max(0) as f64 / 1000.0;
        b.0 = (b.0 + elapsed * RATE_PER_SECOND).min(RATE_BURST);
        b.1 = now;
        if b.0 < 1.0 {
            return false;
        }
        b.0 -= 1.0;
        true
    }

    fn sweep(&mut self, now: i64) {
        self.pending.retain(|_, p| now - p.started_at < ASSEMBLY_TIMEOUT_MS);
    }

    pub fn mark_have(&mut self, id: &str) {
        self.have.insert(id.to_owned());
    }

    pub fn on_packet(&mut self, sender: &str, payload: &[u8], key: Option<&[u8]>, now_ms: i64) -> Outcome {
        if sender.is_empty() {
            return Outcome::NotOurs;
        }
        let Some(h) = wire::parse_header(payload) else { return Outcome::NotOurs };
        if !self.allow(sender, now_ms) {
            return Outcome::Rate;
        }
        if self.have.contains(&h.id) {
            return Outcome::Have;
        }
        let Some(key) = key else { return Outcome::NoKey };
        let Some((header, chunk)) = wire::open_packet(key, payload, sender) else { return Outcome::Auth };
        match self.push(sender, &header, chunk, now_ms) {
            Push::Pending => Outcome::Pending,
            Push::Duplicate => Outcome::Duplicate,
            Push::Rejected => Outcome::Bounds,
            Push::Complete(id, bytes) => {
                if self.have.contains(&id) {
                    return Outcome::Have;
                }
                if check_sound_bytes(&bytes, Some(&id)).is_err() {
                    return Outcome::Invalid;
                }
                Outcome::Complete(id, bytes)
            }
        }
    }

    fn push(&mut self, sender: &str, h: &PacketHeader, chunk: Vec<u8>, now: i64) -> Push {
        self.sweep(now);
        let (idx, total) = (h.index as usize, h.total as usize);
        if total < 1 || total > wire::MAX_CHUNKS || idx >= total || chunk.is_empty() {
            return Push::Rejected;
        }
        if self.pending.get(sender).is_some_and(|p| p.id != h.id) {
            self.pending.remove(sender);
        }
        if self.pending.get(sender).is_some_and(|p| p.total != total) {
            self.pending.remove(sender);
            return Push::Rejected;
        }
        if !self.pending.contains_key(sender) {
            if self.pending.len() >= MAX_PENDING {
                if let Some(oldest) = self.pending.iter().min_by_key(|(_, p)| p.started_at).map(|(k, _)| k.clone()) {
                    self.pending.remove(&oldest);
                }
            }
            self.pending.insert(sender.to_owned(), Pending { id: h.id.clone(), total, chunks: vec![None; total], got: 0, bytes: 0, started_at: now });
        }
        let p = self.pending.get_mut(sender).expect("just inserted");
        if p.chunks[idx].is_some() {
            return Push::Duplicate;
        }
        if p.bytes + chunk.len() > MAX_ENCODED_BYTES {
            self.pending.remove(sender);
            return Push::Rejected;
        }
        p.bytes += chunk.len();
        p.chunks[idx] = Some(chunk);
        p.got += 1;
        if p.got < p.total {
            return Push::Pending;
        }
        let p = self.pending.remove(sender).expect("present");
        let mut out = Vec::with_capacity(p.bytes);
        for c in p.chunks.into_iter().flatten() {
            out.extend(c);
        }
        Push::Complete(p.id, out)
    }

    /// A participant left.
    pub fn forget(&mut self, sender: &str) {
        self.pending.remove(sender);
        self.buckets.remove(sender);
    }

    pub fn reset(&mut self) {
        self.pending.clear();
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
}

enum Push {
    Pending,
    Duplicate,
    Rejected,
    Complete(String, Vec<u8>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrance_sound::content_id;
    use cl_crypto::encoding::b64;

    fn key() -> Vec<u8> {
        wire::derive_key(&b64(&[5u8; 32])).unwrap()
    }

    fn sound(n: usize) -> (String, Vec<u8>) {
        let mut b = vec![0x1a, 0x45, 0xdf, 0xa3];
        b.extend((0..n).map(|i| (i * 7 % 251) as u8));
        (content_id(&b), b)
    }

    #[test]
    fn whole_sound_arrives_out_of_order_and_verifies() {
        let (id, bytes) = sound(20_000);
        let mut pk = wire::seal_sound(&key(), &id, &bytes, "alice").unwrap();
        pk.reverse();
        let mut r = EntranceReceiver::new();
        let k = key();
        assert_eq!(r.on_packet("alice", &pk[0], Some(&k), 0), Outcome::Pending);
        assert_eq!(r.on_packet("alice", &pk[0], Some(&k), 1), Outcome::Duplicate);
        assert_eq!(r.on_packet("alice", &pk[1], Some(&k), 2), Outcome::Pending);
        assert_eq!(r.on_packet("alice", &pk[2], Some(&k), 3), Outcome::Complete(id.clone(), bytes));
        r.mark_have(&id);
        assert_eq!(r.on_packet("alice", &pk[0], Some(&k), 4), Outcome::Have);
    }

    #[test]
    fn rejects_without_key_wrong_sender_wrong_hash_and_foreign_bytes() {
        let (id, bytes) = sound(100);
        let pk = wire::seal_sound(&key(), &id, &bytes, "alice").unwrap();
        let k = key();
        let mut r = EntranceReceiver::new();
        assert_eq!(r.on_packet("alice", &pk[0], None, 0), Outcome::NoKey);
        assert_eq!(r.on_packet("mallory", &pk[0], Some(&k), 1), Outcome::Auth);
        assert_eq!(r.on_packet("alice", b"junk", Some(&k), 2), Outcome::NotOurs);
        // Sealed under the advertised id but the bytes hash to something else: refused whole.
        let wrong = "ffffffffffffffffffffffffffffffff";
        let forged = wire::seal_sound(&k, wrong, &bytes, "alice").unwrap();
        assert_eq!(r.on_packet("alice", &forged[0], Some(&k), 3), Outcome::Invalid);
        // Not a WebM at all.
        let junk = vec![1u8; 50];
        let jid = content_id(&junk);
        let p = wire::seal_sound(&k, &jid, &junk, "alice").unwrap();
        assert_eq!(r.on_packet("alice", &p[0], Some(&k), 4), Outcome::Invalid);
    }

    #[test]
    fn a_flood_is_dropped_before_any_crypto_and_recovers() {
        let (id, bytes) = sound(100);
        let pk = wire::seal_sound(&key(), &id, &bytes, "alice").unwrap();
        let k = key();
        let mut r = EntranceReceiver::new();
        let mut dropped = 0;
        for i in 0..40 {
            if r.on_packet("alice", &pk[0], Some(&k), i) == Outcome::Rate {
                dropped += 1;
            }
        }
        assert!(dropped >= 15, "{dropped}");
        // Another sender is unaffected; the first recovers a token per second.
        assert_ne!(r.on_packet("bob", &pk[0], Some(&k), 50), Outcome::Rate);
        assert_ne!(r.on_packet("alice", &pk[0], Some(&k), 2_000), Outcome::Rate);
    }

    #[test]
    fn one_sound_in_flight_per_sender_and_a_timeout() {
        let k = key();
        let (id1, b1) = sound(20_000);
        let (id2, b2) = sound(19_000);
        let p1 = wire::seal_sound(&k, &id1, &b1, "alice").unwrap();
        let p2 = wire::seal_sound(&k, &id2, &b2, "alice").unwrap();
        let mut r = EntranceReceiver::new();
        r.on_packet("alice", &p1[0], Some(&k), 0);
        r.on_packet("alice", &p2[0], Some(&k), 100); // a new id replaces the old attempt
        assert_eq!(r.pending_count(), 1);
        // 10 s after its first chunk an incomplete sound is dropped.
        assert_eq!(r.on_packet("alice", &p2[1], Some(&k), 20_000), Outcome::Pending);
        assert_eq!(r.on_packet("alice", &p2[2], Some(&k), 20_001), Outcome::Pending, "the new attempt started over, 2 of 3");
    }
}
