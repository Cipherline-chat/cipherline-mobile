//! The out-of-file rollback guard — desktop `services/backupGenerationFloor.ts` `compareToFloor`.
//!
//! The platform remembers, per destination, the `(generation, createdAt)` of the container this
//! device last wrote there (in its encrypted store — never inside a backup). A restore that looks
//! OLDER than that mark is flagged so the user can confirm; the check is advisory and silent when
//! there is nothing to compare.
use cl_crypto::time::parse_iso_ms;

/// Absorbs ordinary clock drift (desktop `FLOOR_CLOCK_SKEW_MS`).
pub const CLOCK_SKEW_MS: i64 = 5 * 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub generation: u64,
    pub created_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaleReason {
    OlderTimestamp,
    OlderGeneration,
}

/// The timestamp settles it in both directions (it is monotone across a destination's life;
/// generation restarts at 1 on every fresh write). Only when it cannot say does generation decide.
pub fn compare(floor: Option<&Mark>, observed: &Mark) -> Option<StaleReason> {
    let floor = floor?;
    if let (Some(seen), Some(mark)) = (parse_iso_ms(&observed.created_at), parse_iso_ms(&floor.created_at)) {
        if seen < mark - CLOCK_SKEW_MS {
            return Some(StaleReason::OlderTimestamp);
        }
        if seen > mark + CLOCK_SKEW_MS {
            return None;
        }
    }
    (observed.generation < floor.generation).then_some(StaleReason::OlderGeneration)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(g: u64, t: &str) -> Mark {
        Mark { generation: g, created_at: t.into() }
    }
    #[test]
    fn no_floor_is_silent() {
        assert_eq!(compare(None, &m(1, "2026-11-14T00:00:00.000Z")), None);
    }
    #[test]
    fn older_timestamp_flags_newer_silences() {
        let f = m(5, "2026-11-14T12:00:00.000Z");
        assert_eq!(compare(Some(&f), &m(9, "2026-11-14T11:00:00.000Z")), Some(StaleReason::OlderTimestamp));
        // A compaction restarts generation at 1 but is newer: no warning.
        assert_eq!(compare(Some(&f), &m(1, "2026-11-14T13:00:00.000Z")), None);
    }
    #[test]
    fn within_skew_falls_back_to_generation() {
        let f = m(5, "2026-11-14T12:00:00.000Z");
        assert_eq!(compare(Some(&f), &m(4, "2026-11-14T12:01:00.000Z")), Some(StaleReason::OlderGeneration));
        assert_eq!(compare(Some(&f), &m(5, "2026-11-14T12:01:00.000Z")), None);
    }
}
