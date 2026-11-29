//! Level curve + points — a port of desktop `utils/levelProgress.ts` / `profileExtras.ts`. The level
//! itself is the SERVER's (`/auth/me` `profile_level`, from the public unlocked list + egg count);
//! this mirror only draws the bar and estimates points for an older server.
use super::catalog::by_id;

pub const MAX_LEVEL: u64 = 10;
pub const LEVEL_1_POINTS: u64 = 3;
pub const EGG_POINT: u64 = 1;
pub const SLOT_LEVELS: [u64; 3] = [3, 6, 10];
pub const BASE_SHOWCASE_SLOTS: u64 = 3;

pub fn points_for_level(n: u64) -> u64 {
    if n == 1 { LEVEL_1_POINTS } else { n * n }
}

/// 0 below `LEVEL_1_POINTS`, then floor(sqrt(points)), capped.
pub fn level_for_points(points: u64) -> u64 {
    if points < LEVEL_1_POINTS {
        return 0;
    }
    let mut l = (points as f64).sqrt().floor() as u64;
    while (l + 1) * (l + 1) <= points { l += 1; }
    while l * l > points { l -= 1; }
    l.min(MAX_LEVEL)
}

pub fn showcase_slots(level: u64) -> u64 {
    BASE_SHOWCASE_SLOTS + SLOT_LEVELS.iter().filter(|l| level >= **l).count() as u64
}

/// Points from a set of unlocked achievement ids (unknown ids score nothing) + an egg count.
pub fn points_from<'a>(unlocked: impl IntoIterator<Item = &'a str>, egg_count: u64) -> u64 {
    let mut seen = std::collections::BTreeSet::new();
    let mut p = 0;
    for id in unlocked {
        if seen.insert(id) {
            if let Some(d) = by_id(id) {
                p += d.tier.points();
            }
        }
    }
    p + egg_count * EGG_POINT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_matches_desktop() {
        assert_eq!(level_for_points(0), 0);
        assert_eq!(level_for_points(2), 0);
        assert_eq!(level_for_points(3), 1);
        assert_eq!(level_for_points(4), 2);
        assert_eq!(level_for_points(8), 2);
        assert_eq!(level_for_points(9), 3);
        assert_eq!(level_for_points(99), 9);
        assert_eq!(level_for_points(100), 10);
        assert_eq!(level_for_points(10_000), 10);
        assert_eq!(points_for_level(1), 3);
        assert_eq!(points_for_level(4), 16);
        assert_eq!(showcase_slots(2), 3);
        assert_eq!(showcase_slots(3), 4);
        assert_eq!(showcase_slots(10), 6);
    }

    #[test]
    fn points_dedupe_and_ignore_unknown() {
        assert_eq!(points_from(["msgs-10", "msgs-10", "nope", "voice-500h", "voice-2000h"], 2), 1 + 3 + 6 + 2);
    }
}
