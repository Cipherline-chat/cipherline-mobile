//! The synced mute record (v2): stamped entries + tombstones. Pure rules, no engine, no clock of its own — the
//! function-for-function mirror of desktop `utils/muteSync.ts` (monorepo), pinned to it by the shared fixtures in
//! `core/cl-sync/tests/fixtures/mute-sync-*.json`. Design: `docs/specs/mute-sync.md`.
//!
//! ```json
//! {"v":2,"mutes":{"<uuid>":{"until":<epoch ms>|null,"at":<epoch ms>}},"gone":{"<uuid>":<epoch ms>}}
//! ```
//!
//! * `mutes` keeps the v1 shape (`until`), so [`crate::timed_mute::parse`] and the desktop v1 reader still read every live mute.
//! * `at` is the entry's modification stamp; `gone` holds tombstones (an unmute, or a mute that lapsed) keyed by the stamp of the change.
//! * A v1 entry has no stamp and reads as `at = 0` (legacy): any stamped change beats it; two legacy entries keep the v1 rule.
//!
//! Merge, per id, last writer wins by stamp. Tie-break on equal stamps, in order: a live mute beats a tombstone; a never-ending mute
//! beats a timed one; the later `until` wins. Symmetric and deterministic, so devices converge whichever merges first.
//! A lapsed entry becomes a tombstone with the SAME stamp (never dropped), so an older, longer copy on an offline device cannot revive
//! it. Tombstones older than 30 days are dropped (a device offline longer can resurrect a never-ending mute it still holds); entries
//! and tombstones are each capped at 2000 (oldest stamps go first).
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::timed_mute::{is_live, MuteDuration, MuteMap};

pub const MAGIC: &str = "CLMUT1";
pub const SLOT: &str = "mutes";
pub const PAYLOAD_VERSION: i64 = 2;
pub const MAX_PAYLOAD_BYTES: usize = 256 * 1024;
pub const ENTRY_MAX: usize = 2000;
pub const TOMBSTONE_MAX: usize = 2000;
pub const TOMBSTONE_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
pub const MAX_FUTURE_SKEW_MS: i64 = 24 * 60 * 60 * 1000;
const ID_MAX: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamped {
    /// `None` = until turned off.
    pub until: Option<i64>,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuteState {
    pub mutes: BTreeMap<String, Stamped>,
    pub gone: BTreeMap<String, i64>,
}

impl MuteState {
    pub fn is_empty(&self) -> bool { self.mutes.is_empty() && self.gone.is_empty() }

    /// The live mutes as the plain `{id: until}` map every decision rule already reads.
    pub fn live(&self, now: i64) -> MuteMap {
        self.mutes.iter().filter(|(_, m)| is_live(m.until, now)).map(|(k, m)| (k.clone(), m.until)).collect()
    }
}

fn safe_id(id: &str) -> bool {
    (1..=ID_MAX).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_time(v: i64, now: i64) -> bool { v >= 0 && v <= now + MAX_FUTURE_SKEW_MS }

fn until_rank(u: Option<i64>) -> i128 { u.map_or(i128::MAX, i128::from) }

#[derive(Clone, Copy)]
struct Rec { at: i64, mute: Option<Stamped> }

fn winner(a: Rec, b: Rec) -> Rec {
    if a.at != b.at { return if a.at > b.at { a } else { b }; }
    match (a.mute, b.mute) {
        (Some(_), None) => a,
        (None, Some(_)) => b,
        (None, None) => a,
        (Some(x), Some(y)) => if until_rank(x.until) >= until_rank(y.until) { a } else { b },
    }
}

fn rec_of(s: &MuteState, id: &str) -> Option<Rec> {
    if let Some(m) = s.mutes.get(id) { return Some(Rec { at: m.at, mute: Some(*m) }); }
    s.gone.get(id).map(|g| Rec { at: *g, mute: None })
}

/// Per-id LWW merge. Pure; the result is pruned against `now`.
pub fn merge(a: &MuteState, b: &MuteState, now: i64) -> MuteState {
    let mut out = MuteState::default();
    let ids: std::collections::BTreeSet<&String> = a.mutes.keys().chain(a.gone.keys()).chain(b.mutes.keys()).chain(b.gone.keys()).collect();
    for id in ids {
        let w = match (rec_of(a, id), rec_of(b, id)) {
            (Some(x), Some(y)) => winner(x, y),
            (Some(x), None) | (None, Some(x)) => x,
            (None, None) => continue,
        };
        match w.mute {
            Some(m) => { out.mutes.insert(id.clone(), Stamped { until: m.until, at: w.at }); }
            None => { out.gone.insert(id.clone(), w.at); }
        }
    }
    prune(&out, now)
}

/// Lapsed entries become tombstones (same stamp); old tombstones and any excess are dropped (oldest first).
pub fn prune(s: &MuteState, now: i64) -> MuteState {
    let mut mutes = s.mutes.clone();
    let mut gone = s.gone.clone();
    for (id, m) in &s.mutes {
        if !is_live(m.until, now) {
            mutes.remove(id);
            let g = gone.entry(id.clone()).or_insert(0);
            *g = (*g).max(m.at);
        }
    }
    gone.retain(|_, at| now - *at <= TOMBSTONE_TTL_MS);
    if mutes.len() > ENTRY_MAX {
        let mut v: Vec<_> = mutes.iter().map(|(k, m)| (k.clone(), m.at)).collect();
        v.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
        for (k, _) in v.into_iter().skip(ENTRY_MAX) { mutes.remove(&k); }
    }
    if gone.len() > TOMBSTONE_MAX {
        let mut v: Vec<_> = gone.iter().map(|(k, at)| (k.clone(), *at)).collect();
        v.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
        for (k, _) in v.into_iter().skip(TOMBSTONE_MAX) { gone.remove(&k); }
    }
    MuteState { mutes, gone }
}

fn next_stamp(s: &MuteState, id: &str, now: i64) -> i64 {
    let prev = s.mutes.get(id).map_or(0, |m| m.at).max(s.gone.get(id).copied().unwrap_or(0));
    now.max(prev + 1)
}

pub fn mute_for(s: &MuteState, id: &str, d: MuteDuration, now: i64) -> MuteState {
    if !safe_id(id) { return s.clone(); }
    let at = next_stamp(s, id, now);
    let mut out = s.clone();
    out.gone.remove(id);
    out.mutes.insert(id.to_owned(), Stamped { until: d.ms().map(|ms| now + ms), at });
    out
}

/// An unmute is a tombstone, so it propagates. Unmuting what is not muted changes nothing.
pub fn unmute(s: &MuteState, id: &str, now: i64) -> MuteState {
    if !s.mutes.contains_key(id) { return s.clone(); }
    let at = next_stamp(s, id, now);
    let mut out = s.clone();
    out.mutes.remove(id);
    out.gone.insert(id.to_owned(), at);
    out
}

/// Same winners, same stamps.
pub fn same(a: &MuteState, b: &MuteState) -> bool { a == b }

/// Parse a stored blob or a downloaded payload, v1 or v2. Untrusted: malformed pieces are dropped (never coerced); a lapsed
/// v1 entry (no stamp to keep) is dropped; a lapsed v2 entry becomes a tombstone. `strict` (a downloaded payload) refuses an
/// oversize payload, non-JSON, and a version newer than this build.
pub fn parse(raw: Option<&str>, now: i64, strict: bool) -> Result<MuteState, String> {
    let Some(raw) = raw else { return Ok(MuteState::default()) };
    if strict && raw.len() > MAX_PAYLOAD_BYTES { return Err("mutes payload too large".into()); }
    let v: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) if strict => return Err("mutes payload is not JSON".into()),
        Err(_) => return Ok(MuteState::default()),
    };
    if !v.is_object() { return Ok(MuteState::default()); }
    if strict && v.get("v").and_then(Value::as_i64).is_some_and(|n| n > PAYLOAD_VERSION) {
        return Err(format!("mutes payload v{} is newer than this build", v["v"]));
    }
    let mut out = MuteState::default();
    if let Some(mutes) = v.get("mutes").and_then(Value::as_object) {
        for (id, rec) in mutes {
            if !safe_id(id) { continue; }
            let at = match rec.get("at") {
                None => 0,
                Some(a) => match a.as_f64().filter(|f| f.is_finite()).map(|f| f as i64) { Some(t) if is_time(t, now) => t, _ => continue },
            };
            match rec.get("until") {
                Some(Value::Null) => { out.mutes.insert(id.clone(), Stamped { until: None, at }); }
                Some(Value::Number(n)) => {
                    let Some(u) = n.as_f64().filter(|f| f.is_finite() && *f >= 0.0 && *f <= i64::MAX as f64).map(|f| f as i64) else { continue };
                    if u > now { out.mutes.insert(id.clone(), Stamped { until: Some(u), at }); }
                    else if at > 0 { let g = out.gone.entry(id.clone()).or_insert(0); *g = (*g).max(at); }
                }
                _ => {}
            }
        }
    }
    if let Some(gone) = v.get("gone").and_then(Value::as_object) {
        for (id, at) in gone {
            let Some(t) = at.as_f64().filter(|f| f.is_finite()).map(|f| f as i64) else { continue };
            if !safe_id(id) || !is_time(t, now) { continue; }
            let g = out.gone.entry(id.clone()).or_insert(0);
            *g = (*g).max(t);
        }
    }
    // An id cannot be both: the newer record decides (equal: the mute, as in the merge).
    let both: Vec<String> = out.mutes.keys().filter(|k| out.gone.contains_key(*k)).cloned().collect();
    for id in both {
        if out.gone[&id] > out.mutes[&id].at { out.mutes.remove(&id); } else { out.gone.remove(&id); }
    }
    Ok(prune(&out, now))
}

/// Canonical form (ids sorted; `BTreeMap` order): byte-identical to desktop's `serializeMuteState`.
pub fn serialize(s: &MuteState) -> String {
    let mut mutes = Map::new();
    for (id, m) in &s.mutes { mutes.insert(id.clone(), json!({ "until": m.until, "at": m.at })); }
    let mut gone = Map::new();
    for (id, at) in &s.gone { gone.insert(id.clone(), json!(at)); }
    json!({ "v": PAYLOAD_VERSION, "mutes": Value::Object(mutes), "gone": Value::Object(gone) }).to_string()
}

/// One-time migration of a legacy permanent per-conversation mute: each id becomes a stamped until-forever entry unless the
/// record already says something about it (an entry, or a tombstone from another device). Returns the new state and whether
/// anything changed; the caller clears the legacy level for every id in `legacy_ids` either way.
pub fn migrate_legacy(s: &MuteState, legacy_ids: &[String], now: i64) -> (MuteState, bool) {
    let mut state = s.clone();
    let mut changed = false;
    for id in legacy_ids {
        if !safe_id(id) || state.mutes.contains_key(id) || state.gone.contains_key(id) { continue; }
        state = mute_for(&state, id, MuteDuration::Forever, now);
        changed = true;
    }
    (state, changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const H: i64 = 3_600_000;
    const T: i64 = NOW - 10 * H;
    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const C: &str = "33333333-3333-4333-8333-333333333333";

    fn st(mutes: &[(&str, Option<i64>, i64)], gone: &[(&str, i64)]) -> MuteState {
        MuteState {
            mutes: mutes.iter().map(|(id, u, at)| (id.to_string(), Stamped { until: *u, at: *at })).collect(),
            gone: gone.iter().map(|(id, at)| (id.to_string(), *at)).collect(),
        }
    }
    fn m(a: &MuteState, b: &MuteState) -> MuteState { merge(a, b, NOW) }

    #[test]
    fn v1_blob_reads_as_legacy_stamp_zero_and_v2_is_readable_by_the_v1_reader() {
        let v1 = r#"{"v":1,"mutes":{"11111111-1111-4111-8111-111111111111":{"until":null},"22222222-2222-4222-8222-222222222222":{"until":1800003600000}}}"#;
        let s = parse(Some(v1), NOW, false).unwrap();
        assert_eq!(s.mutes[A], Stamped { until: None, at: 0 });
        assert_eq!(s.mutes[B], Stamped { until: Some(NOW + H), at: 0 });
        let mut x = mute_for(&MuteState::default(), A, MuteDuration::Forever, NOW);
        x = mute_for(&x, B, MuteDuration::Hour1, NOW);
        x = unmute(&x, B, NOW + 5);
        let old = crate::timed_mute::parse(Some(&serialize(&x)), NOW);
        assert_eq!(old.keys().collect::<Vec<_>>(), vec![A]);
    }

    #[test]
    fn canonical_serialisation_matches_desktop_byte_for_byte() {
        let x = st(&[(C, None, 5), (A, Some(NOW + H), 6)], &[(B, 7)]);
        assert_eq!(serialize(&x), format!(r#"{{"v":2,"mutes":{{"{A}":{{"until":{},"at":6}},"{C}":{{"until":null,"at":5}}}},"gone":{{"{B}":7}}}}"#, NOW + H));
    }

    #[test]
    fn garbage_and_unsafe_ids_are_dropped_never_coerced() {
        assert_eq!(parse(Some("{nope"), NOW, false).unwrap(), MuteState::default());
        let raw = format!(r#"{{"v":2,"mutes":{{"{A}":{{"until":"x","at":1}},"../etc":{{"until":null,"at":1}},"{B}":{{"until":null,"at":{}}},"{C}":{{"until":null,"at":9}}}},"gone":{{"{A}":"y"}}}}"#, NOW * 10);
        assert_eq!(parse(Some(&raw), NOW, false).unwrap().mutes.keys().collect::<Vec<_>>(), vec![C]);
        assert!(parse(Some(r#"{"v":3,"mutes":{}}"#), NOW, true).is_err());
        assert!(parse(Some(&"x".repeat(300 * 1024)), NOW, true).is_err());
        assert!(parse(Some("{nope"), NOW, true).is_err());
    }

    #[test]
    fn lapsed_v2_entry_is_a_tombstone_lapsed_v1_entry_is_nothing() {
        let raw = format!(r#"{{"v":2,"mutes":{{"{A}":{{"until":{},"at":{}}}}},"gone":{{}}}}"#, NOW - 1, T + 100);
        assert_eq!(parse(Some(&raw), NOW, false).unwrap(), st(&[], &[(A, T + 100)]));
        let v1 = format!(r#"{{"v":1,"mutes":{{"{A}":{{"until":{}}}}}}}"#, NOW - 1);
        assert_eq!(parse(Some(&v1), NOW, false).unwrap(), MuteState::default());
    }

    #[test]
    fn mute_then_unmute_leaves_a_newer_tombstone_and_unmuting_nothing_is_a_no_op() {
        let a = mute_for(&MuteState::default(), A, MuteDuration::Forever, NOW);
        let u = unmute(&a, A, NOW);
        assert!(!u.mutes.contains_key(A));
        assert!(u.gone[A] > a.mutes[A].at);
        assert!(u.live(NOW).is_empty());
        assert_eq!(unmute(&MuteState::default(), A, NOW), MuteState::default());
        let again = mute_for(&u, A, MuteDuration::Hour1, NOW);
        assert!(!again.gone.contains_key(A));
        assert!(again.mutes[A].at > u.gone[A]);
    }

    #[test]
    fn newer_unmute_beats_older_mute_in_either_order_and_newer_mute_beats_older_unmute() {
        let a = st(&[(A, None, T + 100)], &[]);
        let b = st(&[], &[(A, T + 200)]);
        assert_eq!(m(&a, &b), b);
        assert_eq!(m(&b, &a), b);
        let c = st(&[(A, None, T + 300)], &[]);
        assert_eq!(m(&c, &b), c);
        assert_eq!(m(&b, &c), c);
    }

    #[test]
    fn equal_stamp_tie_breaks() {
        let t = T + 500;
        assert!(m(&st(&[(A, Some(NOW + H), t)], &[]), &st(&[], &[(A, t)])).mutes.contains_key(A));
        assert!(m(&st(&[], &[(A, t)]), &st(&[(A, Some(NOW + H), t)], &[])).mutes.contains_key(A));
        assert_eq!(m(&st(&[(A, None, t)], &[]), &st(&[(A, Some(NOW + H), t)], &[])).mutes[A].until, None);
        assert_eq!(m(&st(&[(A, Some(NOW + H), t)], &[]), &st(&[(A, Some(NOW + 2 * H), t)], &[])).mutes[A].until, Some(NOW + 2 * H));
    }

    #[test]
    fn legacy_entries_lose_to_any_stamped_change_and_keep_the_v1_rule_between_themselves() {
        assert_eq!(m(&st(&[(A, None, 0)], &[]), &st(&[], &[(A, T + 5)])).gone[A], T + 5);
        assert_eq!(m(&st(&[(A, Some(NOW + H), 0)], &[]), &st(&[(A, Some(NOW + 2 * H), 0)], &[])).mutes[A].until, Some(NOW + 2 * H));
    }

    #[test]
    fn merge_is_commutative_associative_and_idempotent() {
        let x = st(&[(A, None, T + 10), (B, Some(NOW + H), T + 20)], &[(C, T + 30)]);
        let y = st(&[(A, Some(NOW + H), T + 10), (C, None, T + 31)], &[(B, T + 20)]);
        let z = st(&[(B, None, T + 21)], &[(A, T + 9), (C, T + 31)]);
        assert_eq!(m(&x, &y), m(&y, &x));
        assert_eq!(m(&m(&x, &y), &z), m(&x, &m(&y, &z)));
        assert_eq!(m(&x, &x), prune(&x, NOW));
    }

    #[test]
    fn a_lapsed_mute_cannot_be_revived_by_an_older_longer_copy() {
        let offline = st(&[(A, Some(NOW + 10 * H), T + 100)], &[]);
        let shortened = st(&[(A, Some(NOW - 1), T + 200)], &[]);
        let merged = m(&offline, &shortened);
        assert!(!merged.mutes.contains_key(A));
        assert_eq!(merged.gone[A], T + 200);
    }

    #[test]
    fn tombstones_expire_after_30_days_and_everything_is_bounded() {
        let old = st(&[], &[(A, NOW - TOMBSTONE_TTL_MS - 1), (B, NOW - TOMBSTONE_TTL_MS + 1000)]);
        assert_eq!(prune(&old, NOW).gone.keys().collect::<Vec<_>>(), vec![B]);
        let mut many = MuteState::default();
        for i in 0..(ENTRY_MAX + 50) { many.mutes.insert(format!("id-{i}"), Stamped { until: None, at: i as i64 + 1 }); }
        let p = prune(&many, NOW);
        assert_eq!(p.mutes.len(), ENTRY_MAX);
        assert!(!p.mutes.contains_key("id-0"), "oldest stamps go first");
    }

    #[test]
    fn legacy_migration_skips_ids_the_record_already_knows() {
        let base = st(&[], &[(C, 50)]);
        let (s, changed) = migrate_legacy(&base, &[A.into(), C.into()], NOW);
        assert!(changed);
        assert!(s.mutes.contains_key(A) && !s.mutes.contains_key(C));
        let (_, again) = migrate_legacy(&s, &[A.into(), C.into()], NOW);
        assert!(!again, "idempotent");
    }

    // ── fixtures shared with desktop (apps/desktop/src/utils/muteSync.test.ts) ──────────────
    #[derive(Deserialize)]
    struct Case { name: String, now: i64, a: String, b: String, merged: String }
    #[derive(Deserialize)]
    struct Fixture { cases: Vec<Case> }

    #[test]
    fn desktop_written_strings_parse_merge_and_re_encode_byte_identically() {
        let fx: Fixture = serde_json::from_str(include_str!("../tests/fixtures/mute-sync-desktop.json")).unwrap();
        assert!(fx.cases.len() >= 5);
        for c in fx.cases {
            let a = parse(Some(&c.a), c.now, false).unwrap();
            let b = parse(Some(&c.b), c.now, false).unwrap();
            let merged = merge(&a, &b, c.now);
            assert_eq!(serialize(&merged), c.merged, "{}", c.name);
        }
    }

    /// Writes the Rust-encoded fixture the desktop test reads (`MUTE_FIXTURE_OUT=<path> cargo test -p cl-sync mute_state::tests::write_rust_fixture`).
    #[test]
    fn write_rust_fixture() {
        let Ok(out) = std::env::var("MUTE_FIXTURE_OUT") else { return };
        let cases: Vec<Value> = [
            ("rust-mute-vs-newer-unmute", st(&[(A, None, T + 100)], &[]), st(&[], &[(A, T + 200)])),
            ("rust-equal-stamp-tie", st(&[(A, Some(NOW + H), T + 5)], &[]), st(&[(A, None, T + 5)], &[])),
            ("rust-disjoint-with-lapsed", st(&[(A, Some(NOW - 1), T + 7), (B, Some(NOW + 2 * H), T + 8)], &[]), st(&[(C, None, T + 9)], &[])),
            ("rust-older-longer-copy-vs-lapsed-shorter", st(&[(A, Some(NOW + 10 * H), T + 1)], &[]), st(&[(A, Some(NOW - 1), T + 2)], &[])),
            ("rust-legacy-v1-vs-stamped-unmute", st(&[(A, None, 0), (B, Some(NOW + H), 0)], &[]), st(&[(B, Some(NOW + 2 * H), 0)], &[(A, T + 3)])),
        ].into_iter().map(|(name, a, b)| json!({ "name": name, "now": NOW, "a": serialize(&a), "b": serialize(&b), "merged": serialize(&merge(&a, &b, NOW)) })).collect();
        std::fs::write(out, serde_json::to_string_pretty(&json!({ "generatedBy": "core/cl-sync/src/mute_state.rs tests::write_rust_fixture", "cases": cases })).unwrap() + "\n").unwrap();
    }
}
