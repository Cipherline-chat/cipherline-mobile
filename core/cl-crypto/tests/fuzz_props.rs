//! Property-based hostile-input tests for the backup container openers (audit input I-18). `cargo-fuzz` needs a nightly toolchain that
//! this box and CI do not have, so `proptest` drives the openers with arbitrary and header-shaped bytes. Properties: never panics, and
//! never asks its source for more bytes than the file holds (the opener must not allocate on a pointer it has not bounded).
//! Longer run: `PROPTEST_CASES=5000 cargo test -p cl-crypto --test fuzz_props`.
use std::cell::Cell;

use cl_crypto::backup_container::{open_container, ByteSource, ContainerError};
use cl_crypto::backup_v4::{open_any, open_v4_raw};
use proptest::prelude::*;

struct Spy<'a> { bytes: &'a [u8], widest: Cell<usize> }
impl ByteSource for Spy<'_> {
    fn size(&self) -> Result<u64, ContainerError> { Ok(self.bytes.len() as u64) }
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, ContainerError> {
        self.widest.set(self.widest.get().max(len));
        let end = offset.checked_add(len as u64).filter(|e| *e <= self.bytes.len() as u64).ok_or(ContainerError::Format("read past the end".into()))?;
        Ok(self.bytes[offset as usize..end as usize].to_vec())
    }
}

fn cfg() -> ProptestConfig {
    let n = std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(64);
    ProptestConfig { cases: n, failure_persistence: None, ..ProptestConfig::default() }
}

/// A v3-shaped header (magic, salt, ITERATIONS 1 so the key derivation is instant, a hostile index pointer) then random bytes.
fn v3_like() -> impl Strategy<Value = Vec<u8>> {
    (any::<[u8; 16]>(), prop_oneof![Just(1u32), Just(0u32), Just(u32::MAX), 1u32..3], prop_oneof![Just(36u64), Just(u64::MAX), Just(u64::MAX - 10), any::<u64>(), 0u64..200], prop_oneof![Just(0u32), Just(u32::MAX), any::<u32>(), 0u32..200], proptest::collection::vec(any::<u8>(), 0..200))
        .prop_map(|(salt, iters, off, len, tail)| {
            let mut v = vec![0x43, 0x4c, 0x03, 0x00];
            v.extend_from_slice(&salt[..16]);
            v.truncate(20);
            v.extend_from_slice(&iters.to_be_bytes());
            v.extend_from_slice(&off.to_be_bytes());
            v.extend_from_slice(&len.to_be_bytes());
            v.extend(tail);
            v
        })
}

fn v4_like() -> impl Strategy<Value = Vec<u8>> {
    (proptest::collection::vec(any::<u8>(), 109..400), any::<u8>()).prop_map(|(mut tail, flags)| { let mut v = vec![0x43, 0x4c, 0x04, flags]; v.append(&mut tail); v })
}

proptest! {
    #![proptest_config(cfg())]

    #[test]
    fn prop_v3_opener_never_panics_or_over_reads(bytes in prop_oneof![v3_like(), proptest::collection::vec(any::<u8>(), 0..300)]) {
        let s = Spy { bytes: &bytes, widest: Cell::new(0) };
        let _ = open_container(&s, "pw", None);
        prop_assert!(s.widest.get() <= bytes.len(), "asked the source for {} bytes of a {}-byte file", s.widest.get(), bytes.len());
    }

    #[test]
    fn prop_v4_opener_never_panics_or_over_reads(bytes in prop_oneof![v4_like(), proptest::collection::vec(any::<u8>(), 0..300)], key in any::<[u8; 32]>()) {
        let s = Spy { bytes: &bytes, widest: Cell::new(0) };
        let _ = open_v4_raw(&s, &key);
        prop_assert!(s.widest.get() <= bytes.len());
    }

    /// (v4-shaped bytes are not fed to `open_any`: its v4 path derives a key with the header's own iteration count, up to 10M rounds, which
    /// is a deliberate cost of a password open, not a fuzzing target. The raw-key v4 opener above covers the v4 parser.)
    #[test]
    fn prop_open_any_never_panics(bytes in prop_oneof![v3_like(), proptest::collection::vec(any::<u8>(), 0..64)]) {
        let _ = open_any(&bytes, "pw", None);
    }
}
